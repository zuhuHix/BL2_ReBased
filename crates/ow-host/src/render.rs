//! Owner: lane H2-DRAW (extended by H8-MATERIALS, H9-LIGHTMAPS, V4-PBR-NORMALS-LIGHTS-FOG, and WF4-SANCTUARY-LIGHTS). The scene renderer
//! on wgpu: it uploads a [`DrawPlan`] once (LOD 0 vertex and index buffers, one instance buffer, the textures) and
//! draws it alongside optional [`crate::terrain_draw::TerrainRenderer`] and [`crate::bsp_draw::BspRenderer`] passes:
//! each opaque, masked or sky batch as one instanced, indexed draw, each blended instance on its own. Static meshes
//! support diffuse tinting, tangent-space normal maps (via a guarded screen-space cotangent frame), emissive textures
//! and glow colours, bounded dynamic point and spot lights (with configurable distance falloff, smooth spot cones,
//! and per-frame GPU updates), baked lightmaps/shadowmaps, and linear distance fog (bypassed on sky dome geometry).
//! All visual shading approximations remain **UNVERIFIED** in the running game.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Written from the wgpu 30.0.1 API, not from
//! any listing. Decision: `docs/decisions/2026-11/2026-11-16-51-*`.
//!
//! **Depth** is reverse-Z with no far plane ([`crate::frame::perspective_reverse_z_infinite`]): a `Depth32Float`
//! buffer cleared to 0, compare `Greater`.
//!
//! **Front faces.** A draw whose world transform does not mirror uses [`FRONT_FACE`]; a mirroring one
//! ([`crate::frame::Affine::mirrors`]) the other face, `Cw`, as B2 did. [`FRONT_FACE`] is `Ccw`, settled by the drawn
//! test `a_known_triangle_renders_with_each_winding` (module `tests`): a triangle whose index order runs against its
//! stored normal, as the retired UE5 host's OBJ adapter read UE3's order, faces a camera on its normal's side when
//! drawn through the boundary's view and projection with `Ccw`. That UE3 meshes follow that order is the data side
//! of the question: the installed Sanctuary driver counts it (decision 51). One-sided materials cull back faces;
//! two-sided ones cull nothing and light the back side with the flipped normal.
//!
//! **Textures** are decoded one at a time through the source the caller gives (on the installed game,
//! [`crate::scene::Scene::decode_texture`], that is `ow-assets`) and uploaded with every resident mip that halves the
//! one before; the CPU copy is dropped at once. Each material's diffuse is the best of its candidates that decodes
//! ([`crate::draw::pick_from`]): a candidate that does not decode, or has no mip the device takes, is skipped for the
//! next, as the tool skips it; a material with none left is drawn with a plain grey texture. Both are counted.
//!
//! **Normals** go through each instance's normal matrix (the inverse transpose of its 3x3, computed on the CPU in
//! `f64`, [`crate::draw::normal_matrix`]), not the model matrix, so non-uniform scales light slanted faces correctly.
//!
//! **Materials and passes** (lane H8-MATERIALS). Each material slot of the plan has its own bind group: its colour
//! texture (the diffuse, or the sky's time-of-day strip), a data texture (the sky's clouds, uploaded linear), and a
//! uniform with its constant colour, clip value, lit or unlit, blend and sky inputs. A frame draws the sky first
//! (no depth write, no depth test, unlit, so everything else covers it), then the opaque and masked batches (a
//! masked one discards where the diffuse alpha is under its clip value: the diffuse alpha as the opacity mask is the
//! old host's approximation, the graphs being stripped), then every translucent, additive and modulate instance on
//! its own, back to front by its origin, with the depth test and no depth write. Translucent blends by the diffuse
//! alpha, additive adds, modulate multiplies what is behind. A translucent material is drawn only where its opacity
//! has a source the host can read: one with no diffuse is left out of the plan
//! ([`crate::draw::PlanStats::blended_skipped`], which leaves out additive and modulate ones with no diffuse too),
//! one whose diffuse has alpha 255 everywhere (DXT1, say) is left out here
//! ([`UploadStats::translucent_without_alpha`]), and so is any blended one none of whose candidates decodes
//! ([`UploadStats::blended_undecoded`]). Drawn, the first two covered the scene opaquely (Sanctuary's water decals
//! in white, a cloud layer's DXT1 dust as a yellow and black band); their opacity is the stripped graph's.
//! UNVERIFIED: the game draws them, and their look waits for a graph reading. The sky strip is sampled through its
//! own clamped sampler; the other textures repeat.
//!
//! **Baked lighting** (lane H9-LIGHTMAPS). Group 2 binds a batch's light map atlases (coefficients 0 and 1) and its
//! shadow atlas, uploaded linear, with a clamped sampler; vertex buffer 2 holds a per-vertex light map's samples (a
//! zero buffer for every other draw). An instance with a light map takes it as its indirect light instead of the sky
//! term: `coefficient 0 x scale 0 + coefficient 1 x scale 1` (linear texels for `LightMapTexture2D`, or gamma-2.2
//! decoded vertex `FColor` samples `pow(c / 255, 2.2)` for `FLightMap1D`). The sun is then multiplied by the shadow
//! map's visibility: the texel as is for a shadow-factor map, or for a distance field a smooth step of width
//! [`DISTANCE_FIELD_HALF_WIDTH`] around one half. **The decode is a fit, UNVERIFIED**:
//! the coefficient textures' encoding (linear or gamma), how the game combines them and its shadow-map penumbra are
//! not read; only the data path is (decision `2026-11-16-65-*`).
//!
//! **Lighting** ([`Lighting`]) is the packages' when the caller reads them ([`Lighting::from_scene`]): the
//! dominant directional light along its direction, and the sky light as a hemisphere term (its lower colour facing
//! down, its upper colour facing up), the sum scaled by one exposure. Unlit materials take their colour as is.
//!
//! **Targets** are 8-bit RGBA or BGRA, sRGB or not ([`capture_order`]). The shader writes linear colour; on an
//! sRGB target the hardware encodes it, on a plain one it is stored as is (darker). The window's surface asks for an
//! sRGB format when the adapter offers one (`crate::gpu`).
//!
//! **No panic on the device's errors**: they go to the uncaptured-error handler of [`crate::gpu`] in a window run;
//! the headless context of the tests installs its own.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use ow_assets::bsp::BspSurfaceBatch;
use ow_assets::terrain::TerrainMesh;
use ow_assets::texture::{CompressedFormat, CompressedTextureAsset, GpuTexture, TextureAsset};
use ow_core::{DetMap, DetSet};
use ow_core::num::{cos_f64, sqrt_f64};
use wgpu::util::DeviceExt;

use crate::bsp_draw::{BspCameraUniform, BspFogParams, BspLightingUniform, BspMaterialInput, BspRenderer, FLAT_NORMAL};
use crate::camera::{Controls, FlyCamera};
use crate::draw::{
    BatchKey, DrawPlan, Instance, LightMode, MaterialSlot, MeshData, ShadowMode, VERTEX_BYTES,
    back_to_front, normal_matrix_from_cols, pick_from, transform_aabb,
};
use crate::frame::Mat4;
use crate::scene::ExportKey;
use crate::lighting::{
    DEFAULT_DYNAMIC_LIGHT_CULL_DISTANCE_UU, DISCRETE_GPU_MAX_DYNAMIC_LIGHTS, DynamicLight,
    DynamicLightKind, MAX_DYNAMIC_LIGHTS, PostProcessSettings, SceneLights,
    camera_light_importance, select_dynamic_lights,
};
use crate::material::{
    Blend, BspMaterialPaths, DEFAULT_DIELECTRIC_SPECULAR_COLOR, DEFAULT_SPECULAR_POWER,
    SKY_HORIZON_ROW, SKY_TIME_AXIS,
};
pub use crate::postprocess::{DEFAULT_WORLD_INK_STRENGTH, SCENE_HDR_FORMAT};
use crate::postprocess::PostProcessPass;
use crate::sm3_runtime::{
    SM3_MAX_DYNAMIC_LIGHTS, Sm3BatchInput, Sm3BindStats, Sm3FallbackViews, Sm3FrameUniforms,
    Sm3PassKind, Sm3RuntimeScene, Sm3ShaderLibrary, Sm3SkinnedRuntime, Sm3SkinnedSectionInput,
    Sm3TerrainBindStats, Sm3ViewportViews, sm3_shaders_enabled_from_env,
};
use crate::terrain_draw::{TerrainCameraUniform, TerrainLightingUniform, TerrainRenderer};

/// The front face of a draw whose transform does not mirror (module documentation).
pub const FRONT_FACE: wgpu::FrontFace = wgpu::FrontFace::Ccw;
/// The front face of a mirroring draw.
pub const MIRRORED_FRONT_FACE: wgpu::FrontFace = wgpu::FrontFace::Cw;
/// The depth buffer's format.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The clear colour (linear RGBA), a pale sky.
pub const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.45,
    g: 0.6,
    b: 0.8,
    a: 1.0,
};
/// The direction toward the sun (Z-up, normalised in the shader): high, from the south-east.
pub const SUN_DIRECTION: [f32; 3] = [0.35, 0.45, 0.82];
/// Ambient and sun strengths (a viewer's choice, as B2's were).
pub const AMBIENT: f32 = 0.35;
pub const SUN: f32 = 0.75;
/// The grey of an untextured or undecoded draw (sRGB bytes).
pub const GREY: [u8; 4] = [180, 180, 180, 255];
/// Bytes of one instance: the column-major 4x4 world matrix, the normal matrix's three columns (each padded to four
/// floats), then the baked lighting (lane H9): the light map rectangle, the shadow map rectangle, coefficient 0's
/// scale with the light mode, coefficient 1's scale with the shadow mode.
const INSTANCE_BYTES: u64 = 176;
/// Bytes of one per-vertex light map / `OverrideVertexColors` record in vertex buffer 2:
/// `[s0_bgra: u32, s1_bgra: u32, override_bgra: u32, has_vcolor: u32]`.
const VERTEX_LIGHT_BYTES: u64 = 16;
/// Half the width of the band around one half over which a distance-field shadow map goes from shadowed to lit
/// (a host choice: the game's penumbra scale is not read; UNVERIFIED).
pub const DISTANCE_FIELD_HALF_WIDTH: f32 = 0.05;
/// Bytes of the per-frame uniforms: view-projection (64) + 12 core vec4 rows (192) +
/// directional shadow view-projection (64) + 10 shadow/celestial/ToD-specular/SDF/sky/camera/raw-sky vec4 rows (160) = 480 bytes.
const GLOBALS_BYTES: u64 = 480;
/// Bytes of the pre-fog `EdgeApply` uniform buffer (`2 x vec4<f32>` = 32 bytes).
const EDGE_APPLY_UNIFORM_BYTES: u64 = 32;
/// Bytes of the fullscreen `HeightFog` uniform buffer (`mat4x4` + `9 x vec4<f32>` = 208 bytes).
const HEIGHT_FOG_UNIFORM_BYTES: u64 = 208;
/// Bytes of the screen-space directional CSM `LightAttenuationTexture` resolve uniform buffer
/// (`2 x mat4x4<f32>` + `3 x vec4<f32>` = 176 bytes).
const LIGHT_ATTENUATION_UNIFORM_BYTES: u64 = 176;
/// Bytes of the `SceneColorCopy` / `SceneDepthCopy` fullscreen blit uniform buffer (`1 x vec4<f32>`).
const SCENE_COPY_UNIFORM_BYTES: u64 = 16;
/// Exact BL2 classic `HeightFogComponent` inscattering scale `1.0 / ln(2.0)` (`basepass_fog_sky_spec.md` §4.1).
pub const HEIGHT_FOG_INV_LN2: f32 = 1.442_695_04;
/// Exact cooked `Mat_SkyTimeOfDay_Master` `Horizion_track_color_multiplier` (`basepass_fog_sky_spec.md` §5.3).
pub const SKY_HORIZON_TRACK_COLOR_MULT: f32 = 0.20109;
/// Material flag bit (in `material.flags.y`) marking `Master_ArauraBorealis` (`BorealisMesh`) 3D additive sky ribbons.
const MATERIAL_FLAG_BOREALIS_AURORA: u32 = 256;
/// Material flag bit (in `material.flags.y`) marking exact compiled `Master_World` 3-zone stacked `p_Masks` colorizer.
const MATERIAL_FLAG_MASTER_WORLD_COLORIZE: u32 = 512;
/// Material flag bit (in `material.flags.y`) marking exact compiled `Master_Rocks` snow-on-top & zero specular.
const MATERIAL_FLAG_MASTER_ROCKS: u32 = 1024;
/// Material flag bit (in `material.flags.y`) marking exact compiled `Master_IglooWalls` (`3 * IceBlocks_Dif * Snow_Dif`).
const MATERIAL_FLAG_MASTER_IGLOO_WALLS: u32 = 2048;
/// Material flag bit (in `material.flags.y`) marking exact compiled `DecalMaterialSpec` (`BLEND_Modulate` / `BLEND_Translucent`).
const MATERIAL_FLAG_DECAL_SPEC: u32 = 4096;
/// Material flag bit (in `material.flags.y`) marking Menumap `Foliage3TypeCombiner` / `Mati_MainMenuDeco` /
/// `Mat_MainMenuDeadGrass` DXT1 black-backed masked foliage cards (`MENUMAP-EXACT-1`; **UNVERIFIED**).
const MATERIAL_FLAG_FOLIAGE_LUMA_MASK: u32 = 8192;

/// True when `path` is `Menumap`'s dynamic sky dome instance (`Mati_Sky_Dynamic_INST`) whose V-axis
/// horizon cloud UV (`1.7 * v - 0.7`) wraps across the upper dome under SM3 `repeat_sampler`
/// (`MENUMAP-EXACT-1`; strictly scoped so `Glacial_P` / `SouthernShelf_P` / `Sanctuary_P` skies
/// remain untouched).
fn is_menumap_sky_slot(path: &str) -> bool {
    path.to_ascii_lowercase().contains("mati_sky_dynamic_inst")
}

/// True when `path` is one of `Menumap`'s `Foliage3TypeCombiner` / `MainMenuDeco` /
/// `MainMenuDeadGrass` masked shrub/grass slots (`MENUMAP-EXACT-1`).
fn is_menumap_foliage_slot(path: &str) -> bool {
    let lo = path.to_ascii_lowercase();
    lo.contains("mainmenudeco")
        || lo.contains("mainmenudeadgrass")
        || lo.contains("interludedeco")
        || lo.contains("foliage3typecombiner")
}
/// Resolution (width = height) of the real-time directional sun shadow map (**UNVERIFIED** host rendering).
pub const DIRECTIONAL_SHADOW_MAP_SIZE: u32 = 2048;
/// Half-extent (uu) of the camera-centered orthographic directional shadow frustum (covers BL2's ~4500-5000 uu
/// `WholeSceneDynamicShadowRadius`; **UNVERIFIED**).
pub const DIRECTIONAL_SHADOW_HALF_EXTENT_UU: f32 = 3_600.0;
/// Forward focus offset (uu) ahead of the camera eye along look direction for the shadow frustum (**UNVERIFIED**).
pub const DIRECTIONAL_SHADOW_FORWARD_OFFSET_UU: f32 = 1_800.0;
/// Half-depth range (uu) along the light direction for the orthographic shadow frustum (**UNVERIFIED**).
pub const DIRECTIONAL_SHADOW_DEPTH_HALF_UU: f32 = 6_000.0;
/// Default real-time directional shadow strength on sunlit scenes (`1.0` = full direct-sun occlusion matching BL2
/// `ORACLE-LIVE-3`, leaving SkyLight + LightMap indirect bounce intact; **UNVERIFIED**).
pub const DEFAULT_DIRECTIONAL_SHADOW_STRENGTH: f32 = 1.0;
/// Default directional shadow depth comparison bias (NDC depth units; **UNVERIFIED**).
pub const DEFAULT_DIRECTIONAL_SHADOW_BIAS: f32 = 0.000_85;
/// Bytes of one packed GPU dynamic light (4 `vec4<f32>` rows = 64 bytes).
pub const GPU_LIGHT_BYTES: usize = 64;
/// Bytes of the bounded GPU dynamic light uniform buffer: 16-byte header + `MAX_DYNAMIC_LIGHTS` entries.
pub const LIGHTS_BUFFER_BYTES: u64 = (16 + MAX_DYNAMIC_LIGHTS * GPU_LIGHT_BYTES) as u64;
/// Balanced default active dynamic light cap per frame on [`SceneRenderer`] before explicit GPU tier
/// configuration (**UNVERIFIED** host performance budget; between [`INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS`]
/// and [`DISCRETE_GPU_MAX_DYNAMIC_LIGHTS`]).
pub const DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS: usize = 32;
/// Integrated/software/virtual GPU active dynamic light cap per frame on [`SceneRenderer`]
/// (**UNVERIFIED** host performance budget; maps like Sanctuary carry full baked directional lightmaps
/// and vertex lighting across static meshes).
pub const INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS: usize = 16;
/// Minimum distance (uu) beyond a batch's bounding sphere before tiny-detail screen-size culling may
/// skip it on discrete GPUs so nearby props never cull (**UNVERIFIED** host performance heuristic).
pub const DEFAULT_DETAIL_CULL_MIN_DIST_UU: f32 = 900.0;
/// Minimum distance (uu) beyond a batch's bounding sphere before tiny-detail screen-size culling may
/// skip it on integrated/software/virtual GPUs (**UNVERIFIED** host performance heuristic).
pub const INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU: f32 = 700.0;
/// Default angular radius threshold (`radius / distance`, ~3 px at 720p) below which a distant static
/// detail batch is culled (**UNVERIFIED** host performance heuristic).
pub const DEFAULT_DETAIL_CULL_TAN_THRESHOLD: f32 = 0.004;
/// Integrated/software/virtual GPU angular radius threshold (~6 px at 720p; **UNVERIFIED** host
/// performance heuristic).
pub const INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD: f32 = 0.008;
/// Squared camera translation threshold (uu^2, `32^2`) before re-running dynamic light frustum culling
/// (**UNVERIFIED** host caching heuristic).
const LIGHT_CULL_MOVE_THRESHOLD_SQ_UU: f64 = 32.0 * 32.0;
/// Cosine of 3 degrees: camera rotation threshold before re-running dynamic light frustum culling
/// (**UNVERIFIED** host caching heuristic).
const LIGHT_CULL_ROTATION_COS_THRESHOLD: f64 = 0.998_629_534_754_573_8;
/// Default Sanctuary `HeightFogComponent.Height` fallback (world Z in UE3 uu) when `HeightFog` is absent or its
/// `height` is non-finite (`Sanctuary_Light:HeightFog_0.HeightFogComponent_0.Height = 8014.5215`; UNVERIFIED).
pub const DEFAULT_FOG_HEIGHT: f32 = 8_014.5;
/// Default exponential height-fog vertical falloff rate in `1/uu` (scale height ~6,667 uu; UNVERIFIED).
pub const DEFAULT_FOG_HEIGHT_FALLOFF: f32 = 0.000_15;
/// Default warm directional sun inscattering weight in height fog (`0.0..=1.0`; UNVERIFIED).
pub const DEFAULT_FOG_INSCATTER_STRENGTH: f32 = 0.45;
/// Deprecated host rim-lighting strength constant (kept at `0.0` for API compatibility; compiled
/// BL2 D3D9 BasePass shaders bind zero `RimShader_Color` Fresnel terms).
pub const DEFAULT_RIM_STRENGTH: f32 = 0.0;
/// Default blend weight for cooked `PostProcessSettings.RimShader_Color` into world comic rim lighting
/// when present on the active map (UNVERIFIED host approximation).
pub const DEFAULT_RIM_COLOR_BLEND: f32 = 0.55;
/// Minimum upper-hemisphere sky-bounce indirect luminance relative to direct sun luminance for unlightmapped
/// surfaces (`LightMode::None` movers/doors, BSP, and Terrain; clean-room approximation of UE3's missing
/// `DynamicLightEnvironmentComponent` / `IndirectLightingCache` multi-bounce sky GI; UNVERIFIED).
pub const MIN_SKY_UPPER_SUN_RATIO: f32 = 0.46;
/// Minimum lower-hemisphere ground-bounce indirect luminance relative to direct sun luminance for unlightmapped
/// surfaces (clean-room approximation of UE3's sunlit ground bounce; UNVERIFIED).
pub const MIN_SKY_LOWER_SUN_RATIO: f32 = 0.34;
/// Default unit-luminance cool sky bounce tint used when a sunlit scene has no decoded `SkyLight` (UNVERIFIED).
const DEFAULT_SKY_GI_TINT: [f32; 3] = [0.78, 0.96, 1.24];
/// Default unit-luminance warm ground bounce tint used when a sunlit scene has no lower sky colour (UNVERIFIED).
const DEFAULT_GROUND_GI_TINT: [f32; 3] = [1.08, 0.99, 0.87];
/// Unit-luminance cool arctic snow ground-bounce tint used when a scene's sky lower hemisphere or bright
/// atmospheric fog is cool blue so snow shadows stay crisp arctic blue instead of muddy brown (UNVERIFIED).
const COOL_SNOW_GROUND_GI_TINT: [f32; 3] = [0.74, 0.92, 1.32];
/// Soft transition band width (uu) above `HeightFogComponent.Height` over which classic UE3 slab fog
/// tapers smoothly so distant mountain ridges never show a hard cut line (**UNVERIFIED**).
pub const HEIGHT_FOG_SLAB_TAPER_UU: f32 = 900.0;
/// Effective virtual view distance (uu) used when evaluating horizon height fog on `Pass::Sky` geometry
/// so the lower sky dome dissolves seamlessly into distant terrain/glacier fog (**UNVERIFIED**).
pub const SKY_HORIZON_FOG_DISTANCE_UU: f32 = 32_000.0;

/// Depth-only directional sun shadow map caster shader (opaque vertex-only + masked alpha-cutout;
/// **UNVERIFIED** host rendering pass).
const SHADOW_SHADER: &str = r#"
struct ShadowGlobals {
    light_view_proj: mat4x4<f32>,
};

struct ShadowMaterial {
    color: vec4<f32>,
    params: vec4<f32>,
    sky: vec4<f32>,
    flags: vec4<f32>,
    emissive: vec4<f32>,
    specular: vec4<f32>,
    snow: vec4<f32>,
};

@group(0) @binding(0) var<uniform> shadow_globals: ShadowGlobals;
@group(1) @binding(0) var colour: texture_2d<f32>;
@group(1) @binding(1) var colour_sampler: sampler;
@group(1) @binding(3) var<uniform> material: ShadowMaterial;

struct ShadowOpaqueIn {
    @location(0) position: vec3<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
};

struct ShadowMaskedIn {
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
};

struct ShadowMaskedOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_shadow_opaque(v: ShadowOpaqueIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4<f32>(v.position, 1.0);
    return shadow_globals.light_view_proj * world;
}

@vertex
fn vs_shadow_masked(v: ShadowMaskedIn) -> ShadowMaskedOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4<f32>(v.position, 1.0);
    var out: ShadowMaskedOut;
    out.clip = shadow_globals.light_view_proj * world;
    out.uv = v.uv;
    return out;
}

@fragment
fn fs_shadow_masked(in: ShadowMaskedOut) {
    let alpha = textureSample(colour, colour_sampler, in.uv).a * material.color.a;
    if (material.params.z > 0.5 && alpha < material.params.x) {
        discard;
    }
}
"#;

/// Pre-fog linear-HDR multiplicative comic ink pass (`WillowOutline` `FEdgeDetectionPostProcessBlendPixelShader`
/// for world DPG and `FForegroundEdgeDetectionPostProcessBlendPixelShader` for foreground viewmodel DPG;
/// `ink_lut_hud_spec.md` §1.2-1.4; verified against compiled SM3 shader & UPK, **UNVERIFIED** live).
const EDGE_APPLY_SHADER: &str = r#"
struct EdgeApplyUniforms {
    // x = width, y = height, z = near_plane, w = mode (0.0 = world one-sided, 1.0 = foreground two-sided)
    params: vec4<f32>,
    // x = strength (0..1), yzw = reserved
    extra: vec4<f32>,
};

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var<uniform> edge_u: EdgeApplyUniforms;

struct EdgeVertOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_edge_apply(@builtin(vertex_index) vid: u32) -> EdgeVertOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: EdgeVertOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

fn load_depth_clamped(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    return textureLoad(depth_tex, clamp(c, vec2<i32>(0, 0), max_c), 0);
}

@fragment
fn fs_edge_apply(in: EdgeVertOut) -> @location(0) vec4<f32> {
    let strength = clamp(edge_u.extra.x, 0.0, 1.0);
    if (strength <= 1e-4) {
        discard;
    }
    let w = max(edge_u.params.x, 1.0);
    let h = max(edge_u.params.y, 1.0);
    let near_plane = max(edge_u.params.z, 1e-4);
    let is_fg = edge_u.params.w >= 0.5;
    let max_c = vec2<i32>(i32(w) - 1, i32(h) - 1);
    let c = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0, 0), max_c);
    let d_c = textureLoad(depth_tex, c, 0);
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || (!is_fg && d_c <= d_sky_cutoff)) {
        discard;
    }
    let sx = max(i32(round(2.0 * max(w / 1920.0, 1.0))), 1);
    let sy = max(i32(round(2.0 * max(h / 1080.0, 1.0))), 1);
    let d_tl = load_depth_clamped(c + vec2<i32>(-sx, -sy), max_c);
    let d_t  = load_depth_clamped(c + vec2<i32>(  0, -sy), max_c);
    let d_tr = load_depth_clamped(c + vec2<i32>( sx, -sy), max_c);
    let d_l  = load_depth_clamped(c + vec2<i32>(-sx,   0), max_c);
    let d_r  = load_depth_clamped(c + vec2<i32>( sx,   0), max_c);
    let d_bl = load_depth_clamped(c + vec2<i32>(-sx,  sy), max_c);
    let d_b  = load_depth_clamped(c + vec2<i32>(  0,  sy), max_c);
    let d_br = load_depth_clamped(c + vec2<i32>( sx,  sy), max_c);
    let d_sky = near_plane * (1.0 / 65536.0);

    var r_tl = 0.0;
    var r_t  = 0.0;
    var r_tr = 0.0;
    var r_l  = 0.0;
    var r_r  = 0.0;
    var r_bl = 0.0;
    var r_b  = 0.0;
    var r_br = 0.0;
    if (is_fg) {
        r_tl = d_c / select(d_sky, max(d_tl, d_sky), d_tl > 1e-6) - 1.0;
        r_t  = d_c / select(d_sky, max(d_t,  d_sky), d_t  > 1e-6) - 1.0;
        r_tr = d_c / select(d_sky, max(d_tr, d_sky), d_tr > 1e-6) - 1.0;
        r_l  = d_c / select(d_sky, max(d_l,  d_sky), d_l  > 1e-6) - 1.0;
        r_r  = d_c / select(d_sky, max(d_r,  d_sky), d_r  > 1e-6) - 1.0;
        r_bl = d_c / select(d_sky, max(d_bl, d_sky), d_bl > 1e-6) - 1.0;
        r_b  = d_c / select(d_sky, max(d_b,  d_sky), d_b  > 1e-6) - 1.0;
        r_br = d_c / select(d_sky, max(d_br, d_sky), d_br > 1e-6) - 1.0;
    } else {
        let d_min = min(min(min(d_tl, d_t), min(d_tr, d_l)), min(min(d_r, d_bl), min(d_b, d_br)));
        if (d_min > 1e-6 && d_min >= d_c * 0.993) {
            discard;
        }
        r_tl = select(0.0, max(d_c / select(d_sky, max(d_tl, d_sky), d_tl > 1e-6) - 1.0, 0.0), d_tl < d_c);
        r_t  = select(0.0, max(d_c / select(d_sky, max(d_t,  d_sky), d_t  > 1e-6) - 1.0, 0.0), d_t  < d_c);
        r_tr = select(0.0, max(d_c / select(d_sky, max(d_tr, d_sky), d_tr > 1e-6) - 1.0, 0.0), d_tr < d_c);
        r_l  = select(0.0, max(d_c / select(d_sky, max(d_l,  d_sky), d_l  > 1e-6) - 1.0, 0.0), d_l  < d_c);
        r_r  = select(0.0, max(d_c / select(d_sky, max(d_r,  d_sky), d_r  > 1e-6) - 1.0, 0.0), d_r  < d_c);
        r_bl = select(0.0, max(d_c / select(d_sky, max(d_bl, d_sky), d_bl > 1e-6) - 1.0, 0.0), d_bl < d_c);
        r_b  = select(0.0, max(d_c / select(d_sky, max(d_b,  d_sky), d_b  > 1e-6) - 1.0, 0.0), d_b  < d_c);
        r_br = select(0.0, max(d_c / select(d_sky, max(d_br, d_sky), d_br > 1e-6) - 1.0, 0.0), d_br < d_c);
    }

    let gx = 5.0 * (r_tr + r_br - r_tl - r_bl) + 2.0 * (r_r - r_l);
    let gy = 1.2 * (r_tl + r_t + r_tr - r_bl - r_b - r_br);
    let g = sqrt(gx * gx + gy * gy);
    let z_c = min(near_plane / d_c, 65000.0);
    let dist_fade = select(clamp(1.0 - max(z_c - 12000.0, 0.0) * (1.0 / 53000.0), 0.0, 1.0), 1.0, is_fg);
    let edge = select(smoothstep(0.10, 1.00, g), clamp(g, 0.0, 1.0), is_fg) * strength * dist_fade;
    let factor = clamp(1.0 - edge, 0.0, 1.0);
    if (factor > (244.0 / 255.0)) {
        discard;
    }
    return vec4<f32>(factor, factor, factor, 1.0);
}
"#;

/// Fullscreen post-`EdgeApply`, pre-translucency exact BL2 `HeightFog` pass (`FOneLayerFogPixelShader` /
/// `FFourLayerFogPixelShader` + `TExponentialHeightFogPixelShader`; `basepass_fog_sky_spec.md` §4.1-4.2;
/// verified against compiled SM3 shaders & executable CPU builder, **UNVERIFIED** live).
///
/// Outputs `vec4(inscatter_rgb, T_total)` composited over linear HDR `SceneColor` with
/// `Src = One, Dst = SrcAlpha` (`L_out = L_hdr * T_total + inscatter_rgb`).
const HEIGHT_FOG_SHADER: &str = r#"
struct HeightFogUniforms {
    inv_view_proj: mat4x4<f32>,
    // xyz = camera world eye (uu), w = fog1_start (uu)
    eye_start: vec4<f32>,
    // xyz = unit camera forward, w = fog1_end (legacy linear fallback)
    cam_fwd_end: vec4<f32>,
    // xyz = fog1 linear LightColor * LightBrightness, w = fog1_max_opacity (0 disables)
    fog1_color_max: vec4<f32>,
    // x = fog1_density, y = fog1_height, z = fog1_height_falloff, w = fog1_extinction_distance
    fog1_params: vec4<f32>,
    // x = fog1_is_slab (1/0), y = target_w, z = target_h, w = fog2_active (1/0)
    fog1_flags: vec4<f32>,
    // xyz = fog2 linear LightColor * LightBrightness, w = fog2_max_opacity
    fog2_color_max: vec4<f32>,
    // x = fog2_density, y = fog2_height, z = fog2_height_falloff, w = fog2_extinction_distance
    fog2_params: vec4<f32>,
    // x = fog2_start, y = fog2_is_slab (1/0), z = near_plane, w = reserved
    fog2_extra: vec4<f32>,
    // xyz = unit sun_dir (toward sun), w = reserved
    sun_info: vec4<f32>,
};

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var<uniform> fog_u: HeightFogUniforms;

const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;
const SKY_VIRTUAL_DIST: f32 = 100000.0;

struct FogVertOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_height_fog(@builtin(vertex_index) vid: u32) -> FogVertOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: FogVertOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

fn eval_classic_slab_t(
    eye_z: f32,
    dz: f32,
    z_view: f32,
    h_min: f32,
    h_max: f32,
    start_dist: f32,
    density: f32,
    ext_dist: f32,
) -> f32 {
    if (density <= 0.0 || h_max <= h_min) {
        return 1.0;
    }
    let inv_dz = select(1.0 / dz, 1000.0, abs(dz) < 0.001);
    let t_min = clamp((h_min - eye_z) * inv_dz, 0.0, 1.0);
    let t_max = clamp((h_max - eye_z) * inv_dz, 0.0, 1.0);
    let path = abs(t_max - t_min) * max(z_view - start_dist, 0.0);
    if (path <= 0.0) {
        return 1.0;
    }
    if (ext_dist > 0.0 && path >= ext_dist) {
        return 0.0;
    }
    let k = log2(max(1.0 - min(density, 0.999999), 1e-6));
    return clamp(exp2(max(path * k, -60.0)), 0.0, 1.0);
}

fn eval_exp_fog_t(
    eye_z: f32,
    dz: f32,
    euclid_dist: f32,
    start_dist: f32,
    density: f32,
    height: f32,
    height_falloff: f32,
    max_opacity: f32,
    raw_ue3_units: bool,
) -> f32 {
    if (density <= 0.0 || max_opacity <= 0.0 || euclid_dist <= start_dist) {
        return 1.0;
    }
    if (raw_ue3_units) {
        let d0 = density * 0.001;
        let hf = max(height_falloff, 0.0) * 0.001;
        let d_cam = d0 * exp2(-clamp(hf * (eye_z - height), -20.0, 20.0));
        let vz_safe = select(dz, 0.01, abs(dz) < 0.01);
        let x = clamp(vz_safe * hf, -20.0, 20.0);
        let i_line = select((1.0 - exp2(-x)) / x, 0.69314718, abs(x) < 1e-4);
        let tau = max(euclid_dist - start_dist, 0.0) * d_cam * i_line;
        return max(clamp(exp2(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
    }
    let d_eff = max(euclid_dist - start_dist, 0.0);
    let hf = max(height_falloff, 0.0);
    let d_cam = density * exp(-clamp(hf * (eye_z - height), -20.0, 20.0));
    let x = clamp(dz * hf, -20.0, 20.0);
    let i_line = select((1.0 - exp(-x)) / x, 1.0, abs(x) < 1e-4);
    let tau = d_eff * d_cam * i_line;
    return max(clamp(exp(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
}

@fragment
fn fs_height_fog(in: FogVertOut) -> @location(0) vec4<f32> {
    let f1_max = clamp(fog_u.fog1_color_max.w, 0.0, 1.0);
    let f2_active = fog_u.fog1_flags.w > 0.5 && fog_u.fog2_color_max.w > 0.0;
    if (f1_max <= 0.0 && !f2_active) {
        discard;
    }
    let w = max(fog_u.fog1_flags.y, 1.0);
    let h = max(fog_u.fog1_flags.z, 1.0);
    let max_c = vec2<i32>(i32(w) - 1, i32(h) - 1);
    let c = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0, 0), max_c);
    let d_c = textureLoad(depth_tex, c, 0);

    let uv = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(w, h);
    let ndc_x = uv.x * 2.0 - 1.0;
    let ndc_y = 1.0 - uv.y * 2.0;
    let eye = fog_u.eye_start.xyz;
    let cam_fwd = fog_u.cam_fwd_end.xyz;

    var z_view = 0.0;
    var euclid_dist = 0.0;
    var dz = 0.0;
    if (d_c > 1e-6) {
        let hw = fog_u.inv_view_proj * vec4<f32>(ndc_x, ndc_y, d_c, 1.0);
        let world_pos = hw.xyz / max(abs(hw.w), 1e-6) * sign(hw.w);
        let to_frag = world_pos - eye;
        z_view = max(dot(to_frag, cam_fwd), 0.0);
        euclid_dist = length(to_frag);
        dz = world_pos.z - eye.z;
    } else {
        // Sky dome ray at infinite reverse-Z depth: reconstruct unit ray from near plane clip.z = 1.0.
        let hn = fog_u.inv_view_proj * vec4<f32>(ndc_x, ndc_y, 1.0, 1.0);
        let p_near = hn.xyz / max(abs(hn.w), 1e-6) * sign(hn.w);
        let ray_raw = p_near - eye;
        let ray_len = max(length(ray_raw), 1e-6);
        let ray_dir = ray_raw / ray_len;
        let cos_view = max(dot(ray_dir, cam_fwd), 0.01);
        euclid_dist = SKY_VIRTUAL_DIST;
        z_view = SKY_VIRTUAL_DIST * cos_view;
        dz = ray_dir.z * SKY_VIRTUAL_DIST;
    }

    // Legacy linear distance fog fallback (density <= 0.0).
    if (fog_u.fog1_params.x <= 0.0 && !f2_active) {
        let start_d = fog_u.eye_start.w;
        let end_d = fog_u.cam_fwd_end.w;
        if (end_d <= start_d || z_view <= start_d) {
            discard;
        }
        let f = clamp((z_view - start_d) / (end_d - start_d), 0.0, 1.0) * f1_max;
        if (f <= 1e-5) {
            discard;
        }
        return vec4<f32>(fog_u.fog1_color_max.rgb * f, 1.0 - f);
    }

    let f1_is_slab = fog_u.fog1_flags.x > 0.5;
    let f2_is_slab = f2_active && fog_u.fog2_extra.y > 0.5;

    if (f1_is_slab && f2_is_slab) {
        // Exact BL2 disjoint horizontal slabs: top = [H_low, H_high], bottom = [-262144, H_low].
        let swap_order = fog_u.fog2_params.y > fog_u.fog1_params.y;
        let h_top = select(fog_u.fog1_params.y, fog_u.fog2_params.y, swap_order);
        let h_bot = select(fog_u.fog2_params.y, fog_u.fog1_params.y, swap_order);
        let top_start = select(fog_u.eye_start.w, fog_u.fog2_extra.x, swap_order);
        let top_dens  = select(fog_u.fog1_params.x, fog_u.fog2_params.x, swap_order);
        let top_ext   = select(fog_u.fog1_params.w, fog_u.fog2_params.w, swap_order);
        let top_col   = select(fog_u.fog1_color_max.rgb, fog_u.fog2_color_max.rgb, swap_order);
        let bot_start = select(fog_u.fog2_extra.x, fog_u.eye_start.w, swap_order);
        let bot_dens  = select(fog_u.fog2_params.x, fog_u.fog1_params.x, swap_order);
        let bot_ext   = select(fog_u.fog2_params.w, fog_u.fog1_params.w, swap_order);
        let bot_col   = select(fog_u.fog2_color_max.rgb, fog_u.fog1_color_max.rgb, swap_order);

        let t_top = eval_classic_slab_t(eye.z, dz, z_view, h_bot, h_top, top_start, top_dens, top_ext);
        let t_bot = eval_classic_slab_t(eye.z, dz, z_view, SLAB_BOTTOM_Z, h_bot, bot_start, bot_dens, bot_ext);
        let t_total = t_top * t_bot;
        if (t_total >= 0.99999) {
            discard;
        }
        var insc = vec3<f32>(0.0);
        if (eye.z >= h_bot) {
            insc = INV_LN2 * ((1.0 - t_top) * top_col + t_top * (1.0 - t_bot) * bot_col);
        } else {
            insc = INV_LN2 * ((1.0 - t_bot) * bot_col + t_bot * (1.0 - t_top) * top_col);
        }
        return vec4<f32>(insc, t_total);
    }

    let raw_ue3_exp = fog_u.fog2_extra.w > 0.5;
    var t_total = 1.0;
    var inscatter = vec3<f32>(0.0);
    if (f1_max > 0.0 && fog_u.fog1_params.x > 0.0) {
        if (f1_is_slab) {
            let t0 = eval_classic_slab_t(
                eye.z,
                dz,
                z_view,
                SLAB_BOTTOM_Z,
                fog_u.fog1_params.y,
                fog_u.eye_start.w,
                fog_u.fog1_params.x,
                fog_u.fog1_params.w,
            );
            t_total = t0;
            inscatter = INV_LN2 * (1.0 - t0) * fog_u.fog1_color_max.rgb;
        } else {
            let t0 = eval_exp_fog_t(
                eye.z,
                dz,
                euclid_dist,
                fog_u.eye_start.w,
                fog_u.fog1_params.x,
                fog_u.fog1_params.y,
                fog_u.fog1_params.z,
                f1_max,
                raw_ue3_exp,
            );
            t_total = t0;
            inscatter = (1.0 - t0) * fog_u.fog1_color_max.rgb;
        }
    }
    if (f2_active && fog_u.fog2_params.x > 0.0) {
        var t1 = 1.0;
        var insc1 = vec3<f32>(0.0);
        if (f2_is_slab) {
            t1 = eval_classic_slab_t(
                eye.z,
                dz,
                z_view,
                SLAB_BOTTOM_Z,
                fog_u.fog2_params.y,
                fog_u.fog2_extra.x,
                fog_u.fog2_params.x,
                fog_u.fog2_params.w,
            );
            insc1 = INV_LN2 * (1.0 - t1) * fog_u.fog2_color_max.rgb;
        } else {
            t1 = eval_exp_fog_t(
                eye.z,
                dz,
                euclid_dist,
                fog_u.fog2_extra.x,
                fog_u.fog2_params.x,
                fog_u.fog2_params.y,
                fog_u.fog2_params.z,
                fog_u.fog2_color_max.w,
                raw_ue3_exp,
            );
            insc1 = (1.0 - t1) * fog_u.fog2_color_max.rgb;
        }
        inscatter = inscatter + t_total * insc1;
        t_total = t_total * t1;
    }
    if (t_total >= 0.99999) {
        discard;
    }
    return vec4<f32>(inscatter, t_total);
}
"#;

/// Screen-space directional CSM shadow resolve pass producing `LightAttenuationTexture`
/// (`Rgba8Unorm`) for compiled SM3 `TBasePassPixelShaderFDirectionalLightLightMapPolicy` &
/// `TLightPixelShaderFDirectionalLightPolicy` shaders (**UNVERIFIED** against live `Borderlands2.exe`).
///
/// Reconstructs world position and minimum-depth-delta geometric normal from the reverse-Z
/// infinite depth pre-pass, then evaluates the exact same normal-offset + slope-scaled bias +
/// 3x3 PCF + edge-fade directional shadow lookup as Wave 8's `sample_directional_shadow`.
/// Writes `(vis, vis, vis, vis)` (sky / depth == 0 writes `(1.0, 1.0, 1.0, 1.0)`).
const LIGHT_ATTENUATION_SHADER: &str = r#"
struct LightAttenuationUniforms {
    inv_view_proj: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    // xyz = camera world eye (uu), w = target_w
    eye_w: vec4<f32>,
    // xyz = unit sun_dir (toward sun), w = target_h
    sun_dir_h: vec4<f32>,
    // x = shadow_strength (0..1), y = depth_bias, z = 1.0 / shadow_map_size, w = shadow_active (0/1)
    shadow_params: vec4<f32>,
};

@group(0) @binding(0) var scene_depth_tex: texture_depth_2d;
@group(0) @binding(1) var dir_shadow_map: texture_depth_2d;
@group(0) @binding(2) var dir_shadow_sampler: sampler_comparison;
@group(0) @binding(3) var<uniform> la_u: LightAttenuationUniforms;

struct LightAttenVertOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_light_attenuation(@builtin(vertex_index) vid: u32) -> LightAttenVertOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: LightAttenVertOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

fn la_reconstruct_world(coord: vec2<i32>, depth: f32, size: vec2<f32>) -> vec3<f32> {
    let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) / size;
    let ndc_x = uv.x * 2.0 - 1.0;
    let ndc_y = 1.0 - uv.y * 2.0;
    let hw = la_u.inv_view_proj * vec4<f32>(ndc_x, ndc_y, depth, 1.0);
    let w_sign = select(-1.0, 1.0, hw.w >= 0.0);
    return hw.xyz / max(abs(hw.w), 1e-6) * w_sign;
}

@fragment
fn fs_light_attenuation(in: LightAttenVertOut) -> @location(0) vec4<f32> {
    if (la_u.shadow_params.w < 0.5 || la_u.shadow_params.x <= 0.0) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }
    let w = max(la_u.eye_w.w, 1.0);
    let h = max(la_u.sun_dir_h.w, 1.0);
    let size = vec2<f32>(w, h);
    let max_c = vec2<i32>(i32(w) - 1, i32(h) - 1);
    let c = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0, 0), max_c);
    let d_c = textureLoad(scene_depth_tex, c, 0);
    if (d_c <= 1e-6) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }

    let world_pos = la_reconstruct_world(c, d_c, size);
    let c_l = clamp(c + vec2<i32>(-1, 0), vec2<i32>(0, 0), max_c);
    let c_r = clamp(c + vec2<i32>(1, 0), vec2<i32>(0, 0), max_c);
    let c_u = clamp(c + vec2<i32>(0, -1), vec2<i32>(0, 0), max_c);
    let c_d = clamp(c + vec2<i32>(0, 1), vec2<i32>(0, 0), max_c);
    let d_l = textureLoad(scene_depth_tex, c_l, 0);
    let d_r = textureLoad(scene_depth_tex, c_r, 0);
    let d_u = textureLoad(scene_depth_tex, c_u, 0);
    let d_d = textureLoad(scene_depth_tex, c_d, 0);

    var dx_vec = vec3<f32>(0.0, 0.0, 0.0);
    if (d_l > 1e-6 && (d_r <= 1e-6 || abs(d_l - d_c) < abs(d_r - d_c))) {
        dx_vec = world_pos - la_reconstruct_world(c_l, d_l, size);
    } else if (d_r > 1e-6) {
        dx_vec = la_reconstruct_world(c_r, d_r, size) - world_pos;
    }

    var dy_vec = vec3<f32>(0.0, 0.0, 0.0);
    if (d_u > 1e-6 && (d_d <= 1e-6 || abs(d_u - d_c) < abs(d_d - d_c))) {
        dy_vec = world_pos - la_reconstruct_world(c_u, d_u, size);
    } else if (d_d > 1e-6) {
        dy_vec = la_reconstruct_world(c_d, d_d, size) - world_pos;
    }

    let sun_len = length(la_u.sun_dir_h.xyz);
    let sun_dir = select(vec3<f32>(0.0, 0.0, 1.0), la_u.sun_dir_h.xyz / max(sun_len, 1e-6), sun_len > 1e-6);
    var raw_n = cross(dx_vec, dy_vec);
    let to_eye = la_u.eye_w.xyz - world_pos;
    if (dot(raw_n, to_eye) < 0.0) {
        raw_n = -raw_n;
    }
    let n_len = length(raw_n);
    let geom_n = select(sun_dir, raw_n / max(n_len, 1e-6), n_len > 1e-6);

    let n_dot_l = clamp(dot(geom_n, sun_dir), 0.0, 1.0);
    let normal_offset = geom_n * (3.5 + 9.0 * (1.0 - n_dot_l));
    let sc = la_u.shadow_view_proj * vec4<f32>(world_pos + normal_offset, 1.0);
    let uv = vec2<f32>(sc.x * 0.5 + 0.5, 0.5 - sc.y * 0.5);
    if (uv.x <= 0.002 || uv.x >= 0.998 || uv.y <= 0.002 || uv.y >= 0.998 || sc.z <= 0.0005 || sc.z >= 0.9995) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }
    let depth_bias = la_u.shadow_params.y * (1.0 + 2.0 * (1.0 - n_dot_l));
    let cmp_z = clamp(sc.z - depth_bias, 0.0, 1.0);
    let texel = la_u.shadow_params.z;
    var sum = 0.0;
    for (var oy = -1; oy <= 1; oy = oy + 1) {
        for (var ox = -1; ox <= 1; ox = ox + 1) {
            let offset = vec2<f32>(f32(ox), f32(oy)) * texel;
            sum = sum + textureSampleCompareLevel(dir_shadow_map, dir_shadow_sampler, uv + offset, cmp_z);
        }
    }
    let pcf = sum * (1.0 / 9.0);
    let edge_d = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let edge_fade = smoothstep(0.002, 0.06, edge_d);
    let raw_vis = mix(1.0, pcf, edge_fade);
    let vis = mix(1.0, raw_vis, clamp(la_u.shadow_params.x, 0.0, 1.0));
    return vec4<f32>(vis, vis, vis, vis);
}
"#;

/// Fullscreen opaque `SceneColorCopy` + `SceneDepthCopy` resolve shader executed after opaque,
/// masked, terrain, BSP, EdgeApply, and HeightFog passes and BEFORE translucent SM3 shaders
/// (`SceneColorTexture` / `SceneDepthTexture`; **UNVERIFIED** against live `Borderlands2.exe`).
///
/// Writes:
/// - `@location(0)` (`SceneColorCopy`, `Rgba16Float`): `vec4(scene_rgb, linear_depth_clamped)`
///   matching UE3 D3D9 FP16 `SceneColorTexture` (RGB = linear HDR color, A = linear SceneDepth).
/// - `@location(1)` (`SceneDepthCopy`, `Rgba16Float`): `vec4(raw_depth, linear_depth_clamped, 0, 1)`
///   (filterable on 100% of wgpu adapters without requiring `FLOAT32_FILTERABLE`).
const SCENE_COPY_SHADER: &str = r#"
struct SceneCopyUniforms {
    // x = near_plane (uu), y = width, z = height, w = unused
    params: vec4<f32>,
};

@group(0) @binding(0) var src_color: texture_2d<f32>;
@group(0) @binding(1) var src_depth: texture_depth_2d;
@group(0) @binding(2) var<uniform> copy_u: SceneCopyUniforms;

struct SceneCopyVertOut {
    @builtin(position) clip: vec4<f32>,
};

struct SceneCopyFragOut {
    @location(0) color_and_depth: vec4<f32>,
    @location(1) depth_copy: vec4<f32>,
};

@vertex
fn vs_scene_copy(@builtin(vertex_index) vid: u32) -> SceneCopyVertOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: SceneCopyVertOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

@fragment
fn fs_scene_copy(in: SceneCopyVertOut) -> SceneCopyFragOut {
    let w = max(i32(copy_u.params.y), 1);
    let h = max(i32(copy_u.params.z), 1);
    let c = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0, 0), vec2<i32>(w - 1, h - 1));
    let rgb = textureLoad(src_color, c, 0).rgb;
    let d_raw = textureLoad(src_depth, c, 0);
    let near_p = max(copy_u.params.x, 1e-3);
    let linear_z = select(65000.0, min(near_p / max(d_raw, 1e-6), 65000.0), d_raw > 1e-6);
    var out: SceneCopyFragOut;
    out.color_and_depth = vec4<f32>(rgb, linear_z);
    out.depth_copy = vec4<f32>(d_raw, linear_z, 0.0, 1.0);
    return out;
}
"#;

const SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
    // xyz = direction toward sun (Z-up), w = fog_start (uu)
    sun_dir: vec4<f32>,
    // xyz = sun linear colour * brightness, w = fog_end (uu; legacy linear fallback when fog_density == 0)
    sun: vec4<f32>,
    // xyz = sky upper hemisphere linear colour * brightness, w = fog_max_opacity (0..1)
    sky_upper: vec4<f32>,
    // xyz = sky lower hemisphere linear colour * brightness, w = fog_height (world Z uu)
    sky_lower: vec4<f32>,
    // x = exposure, y = fog_density (1/uu; >0 enables UE3 height fog), z = fog_height_falloff (1/uu), w = fog_inscatter_strength
    params: vec4<f32>,
    // xyz = camera world eye position (uu), w = primary fog is_slab (1.0 = classic HeightFogComponent slab, 0.0 = exponential)
    camera_pos: vec4<f32>,
    // xyz = linear height-fog colour, w = primary fog extinction_distance (uu)
    fog_color: vec4<f32>,
    // xyz = cooked PostProcessSettings.RimShader_Color linear RGB, w = blend weight (0.0 disables; UNVERIFIED)
    rim_color: vec4<f32>,
    // xyz = secondary stacked height-fog linear RGB colour, w = secondary fog_max_opacity (0.0 disables)
    fog2_color_max: vec4<f32>,
    // x = fog2_start (uu), y = fog2_density (1/uu), z = fog2_height (world Z uu), w = fog2_height_falloff (1/uu)
    fog2_params: vec4<f32>,
    // x = fog2_is_slab (0/1), y = fog2_extinction_distance (uu), z = override sky strip column (0..1), w = override active (0/1)
    fog2_extra: vec4<f32>,
    // xyz = dynamic Day/Night dominant lightmap diffuse tint D_tod (`GBXDominantLightmapDiffuseColor`),
    // w = sky twilight weight (0.0 disables; UNVERIFIED)
    lightmap_tint: vec4<f32>,
    // Orthographic directional sun shadow-map view-projection matrix (standard depth 0..1; UNVERIFIED).
    shadow_view_proj: mat4x4<f32>,
    // x = shadow_strength (0..1), y = depth bias, z = 1.0 / shadow_map_size, w = shadow_active (0/1; UNVERIFIED)
    shadow_params: vec4<f32>,
    // x = aurora_intensity, y = aurora_ribbon_phase, z = star_visibility, w = star_twinkle_phase (UNVERIFIED)
    celestial_a: vec4<f32>,
    // x = cloud_brightness_scale (default 1.0), y = sunlit_horizon_glow (0..1),
    // z = sky_time_sec (elapsed time for Mat_SkyTimeOfDay_Master & BorealisMesh), w = Horizion_track_color_multiplier (0.20109)
    celestial_b: vec4<f32>,
    // xyz = live sky tint multiplier, w = active flag (>0.5 multiplies Pass::Sky output; UNVERIFIED)
    sky_tint: vec4<f32>,
    // xyz = dynamic Day/Night dominant lightmap specular tint S_tod (`GBXDominantLightmapSpecularColor`),
    // w = SDF ShadowMap2D P_z (`ShadowExponent`)
    tod_spec_sdf: vec4<f32>,
    // x = SDF ShadowMap2D P_x, y = SDF ShadowMap2D P_y, z = opaque inline fog enable (0.0 when fullscreen HeightFog runs),
    // w = blended fog enable (1.0 normal, 0.0 in NoFogNoPost/NoDShadowNoFogNoPost)
    sdf_sky_ctrl: vec4<f32>,
    // x = Matinee sky_brightness (>0 overrides material.sky.y), y = Matinee p_CouldBrightness (>=0 overrides material.sky.z),
    // z = Matinee Sun_spot_brightness (default 2.0), w = Matinee cloud_cap_opacity (>0 overrides material.sky.w)
    sky_mat_params: vec4<f32>,
    // xyz = unit camera forward (for view-space SceneDepth HeightFog), w = has_borealis_mesh (1.0 if BorealisMesh is present)
    cam_fwd_ctrl: vec4<f32>,
    // xyz = raw cooked SkyLight upper hemisphere (unboosted, for exact lightmapped BasePass), w = raw_ue3_exp_fog (0/1)
    raw_sky_upper: vec4<f32>,
    // xyz = raw cooked SkyLight lower hemisphere (unboosted, for exact lightmapped BasePass), w = unused
    raw_sky_lower: vec4<f32>,
};

struct GpuLight {
    // xyz = world position (uu), w = 1.0 / radius
    pos_inv_radius: vec4<f32>,
    // xyz = linear colour * brightness, w = kind (0.0 = point, 1.0 = spot)
    color_kind: vec4<f32>,
    // xyz = unit shine direction (spot), w = cos(outer_cone)
    dir_cos_outer: vec4<f32>,
    // x = cos(inner_cone), y = falloff_exponent, z = is_static_baked (1.0 = baked static light, 0.0 = true dynamic), w = unused
    cone_params: vec4<f32>,
};

struct LightBuffer {
    // x = active dynamic light count (0..=128)
    count: vec4<u32>,
    lights: array<GpuLight, 128>,
};

struct Material {
    // xyz = constant linear colour or diffuse tint multiplier, w = 1.0
    color: vec4<f32>,
    // x clip, y unlit, z masked, w alpha mode (0 opaque, 1 translucent, 2 additive, 3 modulate)
    params: vec4<f32>,
    // x strip column, y sky brightness, z cloud brightness, w calibrated cloud cap opacity (sky) or fog bypass >= 0.5 (non-sky)
    sky: vec4<f32>,
    // x sky, y sky horizon row (sky) or material shader bitmask (non-sky:
    //   bit 0 = Mat_FrozenLake, bit 1 = Mat_WorldMap 3-channel mask,
    //   bit 2 = Mat_MountainDistant rock/snow blend, bit 3 = Master_World OverrideVertexColors,
    //   bit 4 = allowlisted DMat_GrafittoBurrito dark-ink decal),
    // z normal map strength (0 disables), w reserved (0.0)
    flags: vec4<f32>,
    // xyz = linear emissive colour / multiplier, w = has_specular_map (0.0 or 1.0)
    emissive: vec4<f32>,
    // xyz = linear specular colour, w = specular_power (clamped 4..128)
    specular: vec4<f32>,
    // xyz = linear snow top-coat colour, w = snow coverage (0.0 disables; >0 enables world-up snow blend)
    snow: vec4<f32>,
    // Extended W8-4 compiled BL2 shader parameters (Master_World sw_Colorize, Master_Rocks,
    // Master_IglooWalls, DecalMaterialSpec; zeroed for ordinary slots).
    ext0: vec4<f32>,
    ext1: vec4<f32>,
    ext2: vec4<f32>,
    ext3: vec4<f32>,
    ext4: vec4<f32>,
    ext5: vec4<f32>,
    ext6: vec4<f32>,
    ext7: vec4<f32>,
    ext8: vec4<f32>,
    ext9: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<uniform> dynamic_lights: LightBuffer;
@group(0) @binding(2) var dir_shadow_map: texture_depth_2d;
@group(0) @binding(3) var dir_shadow_sampler: sampler_comparison;
@group(1) @binding(0) var colour: texture_2d<f32>;
@group(1) @binding(1) var colour_sampler: sampler;
@group(1) @binding(2) var data: texture_2d<f32>;
@group(1) @binding(3) var<uniform> material: Material;
// The sky strip's own sampler: clamped, so a column or row at the strip's edge does not blend with the other edge.
@group(1) @binding(4) var strip_sampler: sampler;
@group(1) @binding(5) var normal_map: texture_2d<f32>;
@group(1) @binding(6) var emissive_map: texture_2d<f32>;
@group(1) @binding(7) var specular_map: texture_2d<f32>;
@group(2) @binding(0) var light_map_0: texture_2d<f32>;
@group(2) @binding(1) var light_map_1: texture_2d<f32>;
@group(2) @binding(2) var shadow_map: texture_2d<f32>;
@group(2) @binding(3) var light_sampler: sampler;

const DISTANCE_FIELD_HALF_WIDTH: f32 = 0.05;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>,
    @location(8) n1: vec4<f32>,
    @location(9) n2: vec4<f32>,
    @location(10) light_uv: vec2<f32>,
    // Light map rectangle, shadow map rectangle, (scale 0, light mode), (scale 1, shadow mode).
    @location(11) l0: vec4<f32>,
    @location(12) l1: vec4<f32>,
    @location(13) l2: vec4<f32>,
    @location(14) l3: vec4<f32>,
    // Per-vertex light map samples (s0, s1) plus per-instance OverrideVertexColors (override_bgra, has_vcolor).
    // Packed into one Uint32x4 attribute so total vertex attributes stay within the 16-attribute default limit.
    @location(15) samples: vec4<u32>,
};

struct DepthVertexIn {
    @location(0) position: vec3<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
};

struct VertexOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light_uv: vec2<f32>,
    @location(3) @interpolate(flat) l0: vec4<f32>,
    @location(4) @interpolate(flat) l1: vec4<f32>,
    @location(5) @interpolate(flat) l2: vec4<f32>,
    @location(6) @interpolate(flat) l3: vec4<f32>,
    @location(7) s0: vec3<f32>,
    @location(8) s1: vec3<f32>,
    @location(9) world_pos: vec3<f32>,
    @location(10) vcolor: vec4<f32>,
    @location(11) vcolor_flag: f32,
    @location(12) shadow_1d: vec2<f32>,
};

// Lightweight position-only vertex-only depth pre-pass entry point: matches `vs_main`'s exact
// `globals.view_proj * (model * vec4<f32>(v.position, 1.0))` clip transform with `@invariant` so
// the subsequent opaque color pass can use hardware Early-Z `CompareFunction::Equal` with zero
// fragment overdraw (**UNVERIFIED** host rendering optimization).
@vertex
fn vs_depth_prepass(v: DepthVertexIn) -> @invariant @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4<f32>(v.position, 1.0);
    return globals.view_proj * world;
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    var world = model * vec4<f32>(v.position, 1.0);
    // Exact Master_ArauraBorealis vertex wave displacement along world Z (`basepass_fog_sky_spec.md` §5.2).
    let mat_flags = u32(round(max(material.flags.y, 0.0)));
    if ((mat_flags & 256u) != 0u) {
        let sky_t = globals.celestial_b.z;
        world.z = world.z + 3000.0 * sin(6.2831853 * (2.0e-5 * world.x + 0.1 * sky_t));
    }
    var out: VertexOut;
    out.clip = globals.view_proj * world;
    let normal_matrix = mat3x3<f32>(v.n0.xyz, v.n1.xyz, v.n2.xyz);
    out.normal = normal_matrix * v.normal;
    out.uv = v.uv;
    out.light_uv = v.light_uv;
    out.l0 = v.l0;
    out.l1 = v.l1;
    out.l2 = v.l2;
    out.l3 = v.l3;
    // Per-vertex FLightMap1D quantized FColor samples are gamma-2.2 encoded (strictly guarded pow base).
    let raw_s0 = unpack4x8unorm(v.samples.x).zyx;
    let raw_s1 = unpack4x8unorm(v.samples.y).zyx;
    out.s0 = select(vec3<f32>(0.0), pow(max(raw_s0, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s0 > vec3<f32>(0.0));
    out.s1 = select(vec3<f32>(0.0), pow(max(raw_s1, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s1 > vec3<f32>(0.0));
    // Per-instance OverrideVertexColors packed as BGRA -> RGBA linear unorm;
    // v.samples.w packs bit 0 = has_vcolor, bit 1 = has_shadow_1d, bits 16..31 = 16-bit ShadowMap1D visibility.
    out.vcolor = unpack4x8unorm(v.samples.z).zyxw;
    out.vcolor_flag = f32(v.samples.w & 1u);
    out.shadow_1d = vec2<f32>(
        f32(v.samples.w >> 16u) * (1.0 / 65535.0),
        f32((v.samples.w >> 1u) & 1u),
    );
    out.world_pos = world.xyz;
    return out;
}

// Projects world-space view_dir into the local tangent frame (guarded against degenerate UV derivatives).
fn view_to_tangent_space(
    unit_n: vec3<f32>,
    view_dir: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
) -> vec3<f32> {
    let dp2_perp = cross(dp2, unit_n);
    let dp1_perp = cross(unit_n, dp1);
    let tangent = dp2_perp * duv1.x + dp1_perp * duv2.x;
    let bitangent = dp2_perp * duv1.y + dp1_perp * duv2.y;
    let t_len = length(tangent);
    let b_len = length(bitangent);
    if (t_len <= 1e-6 || b_len <= 1e-6) {
        let up_ref = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(unit_n.z) > 0.9);
        let t_fb = normalize(cross(up_ref, unit_n));
        let b_fb = cross(unit_n, t_fb);
        return vec3<f32>(dot(view_dir, t_fb), dot(view_dir, b_fb), max(dot(view_dir, unit_n), 0.1));
    }
    let t = tangent / t_len;
    let b = bitangent / b_len;
    return vec3<f32>(dot(view_dir, t), dot(view_dir, b), max(dot(view_dir, unit_n), 0.1));
}

fn hash21(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453);
}

fn value_noise_2d(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i + vec2<f32>(0.0, 0.0));
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Smooth grayscale shoreline breakup noise matching WaterHqNoise_Gray at UV * 8.0 (UNVERIFIED live calibration).
fn frozen_lake_noise(uv: vec2<f32>) -> f32 {
    let p = uv * 8.0;
    let n0 = value_noise_2d(p);
    let n1 = value_noise_2d(p * 2.03 + vec2<f32>(17.3, 9.1));
    return clamp(n0 * 0.65 + n1 * 0.35, 0.0, 1.0);
}

// World-space glacial frost patches (x) and subtle ridged fracture veins (y) for `Mat_FrozenLake`
// so large UV0 [0..1] ice plates show surface depth and sheen breakup (UNVERIFIED live calibration).
fn frozen_lake_frost_detail(world_xy: vec2<f32>) -> vec2<f32> {
    let p0 = world_xy * (1.0 / 260.0);
    let rot_xy = vec2<f32>(
        world_xy.x * 0.8660254 - world_xy.y * 0.5,
        world_xy.x * 0.5 + world_xy.y * 0.8660254,
    );
    let p1 = rot_xy * (1.0 / 115.0) + vec2<f32>(11.7, 23.4);
    let frost_patch = clamp(value_noise_2d(p0) * 0.62 + value_noise_2d(p1) * 0.38, 0.0, 1.0);
    let r0 = 1.0 - abs(value_noise_2d(world_xy * (1.0 / 190.0) + vec2<f32>(3.1, 7.4)) * 2.0 - 1.0);
    let r1 = 1.0 - abs(value_noise_2d(p1 * 1.45 + vec2<f32>(5.9, 13.2)) * 2.0 - 1.0);
    let crack_vein = clamp(pow(max(r0, 1e-6), 5.0) * 0.65 + pow(max(r1, 1e-6), 6.0) * 0.45, 0.0, 1.0);
    return vec2<f32>(frost_patch, crack_vein);
}

// 3x3 PCF directional sun shadow map lookup with normal-offset and slope-scaled depth bias
// (uses textureSampleCompareLevel so calls remain legal under non-uniform branches; UNVERIFIED).
fn sample_directional_shadow(world_pos: vec3<f32>, geom_n: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    if (globals.shadow_params.w < 0.5 || globals.shadow_params.x <= 0.0) {
        return 1.0;
    }
    let n_dot_l = clamp(dot(geom_n, sun_dir), 0.0, 1.0);
    let normal_offset = geom_n * (3.5 + 9.0 * (1.0 - n_dot_l));
    let sc = globals.shadow_view_proj * vec4<f32>(world_pos + normal_offset, 1.0);
    let uv = vec2<f32>(sc.x * 0.5 + 0.5, 0.5 - sc.y * 0.5);
    if (uv.x <= 0.002 || uv.x >= 0.998 || uv.y <= 0.002 || uv.y >= 0.998 || sc.z <= 0.0005 || sc.z >= 0.9995) {
        return 1.0;
    }
    let depth_bias = globals.shadow_params.y * (1.0 + 2.0 * (1.0 - n_dot_l));
    let cmp_z = clamp(sc.z - depth_bias, 0.0, 1.0);
    let texel = globals.shadow_params.z;
    var sum = 0.0;
    for (var oy = -1; oy <= 1; oy = oy + 1) {
        for (var ox = -1; ox <= 1; ox = ox + 1) {
            let offset = vec2<f32>(f32(ox), f32(oy)) * texel;
            sum = sum + textureSampleCompareLevel(dir_shadow_map, dir_shadow_sampler, uv + offset, cmp_z);
        }
    }
    let pcf = sum * (1.0 / 9.0);
    let edge_d = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let edge_fade = smoothstep(0.002, 0.06, edge_d);
    return mix(1.0, pcf, edge_fade);
}

// Layered translucent Glacial aurora borealis ribbons across the upper twilight/night hemisphere
// in emerald-cyan (#38e8b8 linear) with faint violet upper edge (#7068e8 linear; UNVERIFIED).
fn eval_glacial_aurora(ray_dir: vec3<f32>, intensity: f32, phase: f32) -> vec3<f32> {
    if (intensity <= 1e-4 || ray_dir.z <= 0.08) {
        return vec3<f32>(0.0);
    }
    let elev = clamp(ray_dir.z, 0.0, 1.0);
    let v_fade = smoothstep(0.10, 0.24, elev) * (1.0 - smoothstep(0.65, 0.92, elev));
    if (v_fade <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let az = atan2(ray_dir.y, ray_dir.x);
    let dome_uv = ray_dir.xy / (elev + 0.35);
    let t = phase * 6.2831853;

    // Layer 1: Primary crisp arching emerald-cyan aurora ribbon (integer azimuth harmonics +
    // continuous dome_uv noise so there is zero seam across atan2 = +/-pi).
    let wave1 = sin(az * 2.0 + t * 0.5 + 0.6) * 0.075 + sin(az * 5.0 - t * 0.35 + 1.4) * 0.032;
    let d1 = elev - (0.35 + wave1);
    let asym1 = select(d1 * 2.1, d1 * 0.85, d1 > 0.0);
    let band1_core = exp(-min(asym1 * asym1 * 280.0, 20.0));
    let streak1 = 0.55 + 0.45 * value_noise_2d(dome_uv * 3.4 + vec2<f32>(t * 0.22, -t * 0.14));
    let curtain1 = band1_core * streak1;

    // Layer 2: Secondary fainter higher ribbon accent (integer harmonics, seamless 360 deg).
    let wave2 = sin(az * 2.0 - t * 0.4 + 2.5) * 0.065 + cos(az * 4.0 + t * 0.3) * 0.028;
    let d2 = elev - (0.46 + wave2);
    let asym2 = select(d2 * 2.2, d2 * 0.90, d2 > 0.0);
    let band2_core = exp(-min(asym2 * asym2 * 340.0, 20.0));
    let streak2 = 0.50 + 0.50 * value_noise_2d(dome_uv * 2.6 + vec2<f32>(t * 0.15, -t * 0.1));
    let curtain2 = band2_core * streak2 * 0.55;

    let total_ribbon = clamp(curtain1 + curtain2, 0.0, 1.2);
    let upper_edge = smoothstep(0.02, 0.14, max(d1, d2));
    let emerald_cyan = vec3<f32>(0.045, 0.80, 0.50);
    let violet_top = vec3<f32>(0.18, 0.16, 0.82);
    let ribbon_col = mix(emerald_cyan, violet_top, upper_edge * 0.38);
    return ribbon_col * (total_ribbon * v_fade * clamp(intensity, 0.0, 2.0) * 0.30);
}

// Multi-scale procedural pinpoint starfield across the upper twilight/night sky hemisphere,
// smoothly faded near the horizon and masked behind cloud cover (UNVERIFIED).
fn eval_sky_starfield(ray_dir: vec3<f32>, visibility: f32, twinkle_phase: f32, cloud_cov: f32) -> vec3<f32> {
    if (visibility <= 1e-4 || ray_dir.z <= 0.06) {
        return vec3<f32>(0.0);
    }
    let horiz_fade = smoothstep(0.08, 0.26, ray_dir.z);
    let cloud_mask = clamp(1.0 - cloud_cov * 0.85, 0.0, 1.0);
    if (horiz_fade * cloud_mask <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let sph = (ray_dir.xy / (ray_dir.z + 0.35)) * 52.0;
    var star_sum = 0.0;
    var tint_shift = 0.0;

    let cell1 = floor(sph);
    let f1 = fract(sph) - vec2<f32>(0.5);
    let h1 = hash21(cell1);
    if (h1 > 0.962) {
        let j1 = vec2<f32>(hash21(cell1 + vec2<f32>(13.7, 5.1)), hash21(cell1 + vec2<f32>(3.3, 29.9))) - vec2<f32>(0.5);
        let d1 = length(f1 - j1 * 0.52);
        let twinkle = 0.74 + 0.26 * sin(twinkle_phase * 6.2831853 + h1 * 97.0);
        let pt1 = smoothstep(0.18, 0.02, d1) * twinkle * ((h1 - 0.962) / 0.038);
        star_sum = star_sum + pt1 * 0.95;
        tint_shift = hash21(cell1 + vec2<f32>(41.2, 19.8));
    }

    let sph2 = sph * 2.15 + vec2<f32>(17.3, 9.7);
    let cell2 = floor(sph2);
    let f2 = fract(sph2) - vec2<f32>(0.5);
    let h2 = hash21(cell2);
    if (h2 > 0.972) {
        let j2 = vec2<f32>(hash21(cell2 + vec2<f32>(7.1, 21.4)), hash21(cell2 + vec2<f32>(31.2, 11.6))) - vec2<f32>(0.5);
        let d2 = length(f2 - j2 * 0.48);
        let pt2 = smoothstep(0.16, 0.02, d2) * ((h2 - 0.972) / 0.028);
        star_sum = star_sum + pt2 * 0.50;
    }

    let star_col = mix(vec3<f32>(0.82, 0.92, 1.0), vec3<f32>(1.0, 0.95, 0.86), tint_shift);
    return star_col * (star_sum * horiz_fade * cloud_mask * clamp(visibility, 0.0, 2.0));
}

// Clean-room screen-space cotangent frame perturbation guarded against degenerate/zero derivatives (UNVERIFIED).
fn perturb_normal(
    unit_n: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
    map_sample: vec3<f32>,
    strength: f32,
) -> vec3<f32> {
    let dp2_perp = cross(dp2, unit_n);
    let dp1_perp = cross(unit_n, dp1);
    let tangent = dp2_perp * duv1.x + dp1_perp * duv2.x;
    let bitangent = dp2_perp * duv1.y + dp1_perp * duv2.y;
    let max_sq = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if (max_sq <= 1e-8) {
        return unit_n;
    }
    let inv_max = inverseSqrt(max_sq);
    let t = tangent * inv_max;
    let b = bitangent * inv_max;

    let map_xy = (map_sample.xy * 2.0 - 1.0) * strength;
    let map_z = max(map_sample.z * 2.0 - 1.0, 0.001);
    let perturbed = t * map_xy.x + b * map_xy.y + unit_n * map_z;
    let p_len = length(perturbed);
    if (p_len <= 1e-6) {
        return unit_n;
    }
    return perturbed / p_len;
}

// Exact BL2 HeightFogComponent (disjoint horizontal slabs, sharp ceiling at Height, view-space
// SceneDepth, ExtinctionDistance forcing T = 0.0, and 1/ln(2) inscattering) + ExponentialHeightFogComponent
// (`basepass_fog_sky_spec.md` §4.1-4.2; used for blended passes after fullscreen HeightFog).
const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;

fn eval_classic_slab_transmittance(
    eye_z: f32,
    dz: f32,
    z_view: f32,
    h_min: f32,
    h_max: f32,
    start_dist: f32,
    density: f32,
    ext_dist: f32,
) -> f32 {
    if (density <= 0.0 || h_max <= h_min) {
        return 1.0;
    }
    let inv_dz = select(1.0 / dz, 1000.0, abs(dz) < 0.001);
    let t_min = clamp((h_min - eye_z) * inv_dz, 0.0, 1.0);
    let t_max = clamp((h_max - eye_z) * inv_dz, 0.0, 1.0);
    let path = abs(t_max - t_min) * max(z_view - start_dist, 0.0);
    if (path <= 0.0) {
        return 1.0;
    }
    if (ext_dist > 0.0 && path >= ext_dist) {
        return 0.0;
    }
    let k = log2(max(1.0 - min(density, 0.999999), 1e-6));
    return clamp(exp2(max(path * k, -60.0)), 0.0, 1.0);
}

fn eval_exp_fog_transmittance(
    eye_z: f32,
    dz: f32,
    euclid_dist: f32,
    start_dist: f32,
    density: f32,
    height: f32,
    height_falloff: f32,
    max_opacity: f32,
    raw_ue3_units: bool,
) -> f32 {
    if (density <= 0.0 || max_opacity <= 0.0 || euclid_dist <= start_dist) {
        return 1.0;
    }
    if (raw_ue3_units) {
        let d0 = density * 0.001;
        let hf = max(height_falloff, 0.0) * 0.001;
        let d_cam = d0 * exp2(-clamp(hf * (eye_z - height), -20.0, 20.0));
        let vz_safe = select(dz, 0.01, abs(dz) < 0.01);
        let x = clamp(vz_safe * hf, -20.0, 20.0);
        let i_line = select((1.0 - exp2(-x)) / x, 0.69314718, abs(x) < 1e-4);
        let tau = max(euclid_dist - start_dist, 0.0) * d_cam * i_line;
        return max(clamp(exp2(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
    }
    let d_eff = max(euclid_dist - start_dist, 0.0);
    let hf = max(height_falloff, 0.0);
    let d_cam = density * exp(-clamp(hf * (eye_z - height), -20.0, 20.0));
    let x = clamp(dz * hf, -20.0, 20.0);
    let i_line = select((1.0 - exp(-x)) / x, 1.0, abs(x) < 1e-4);
    let tau = d_eff * d_cam * i_line;
    return max(clamp(exp(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
}

struct CombinedFog {
    transmittance: f32,
    inscatter: vec3<f32>,
};

fn eval_combined_height_fog(eye_z: f32, frag_z: f32, z_view: f32, euclid_dist: f32) -> CombinedFog {
    let fog_start = globals.sun_dir.w;
    let fog_end = globals.sun.w;
    let fog_max = clamp(globals.sky_upper.w, 0.0, 1.0);
    let fog_height = globals.sky_lower.w;
    let fog_density = globals.params.y;
    let fog_falloff = globals.params.z;
    let fog_is_slab = globals.camera_pos.w > 0.5;
    let fog_extinction = globals.fog_color.w;

    let fog2_max = clamp(globals.fog2_color_max.w, 0.0, 1.0);
    let fog2_active = fog2_max > 0.0 && globals.fog2_params.y > 0.0;
    if (fog_max <= 0.0 && !fog2_active) {
        return CombinedFog(1.0, vec3<f32>(0.0));
    }

    let dz = frag_z - eye_z;
    if (fog_density <= 0.0 && !fog2_active) {
        if (fog_end <= fog_start || z_view <= fog_start) {
            return CombinedFog(1.0, vec3<f32>(0.0));
        }
        let f = clamp((z_view - fog_start) / (fog_end - fog_start), 0.0, 1.0) * fog_max;
        return CombinedFog(1.0 - f, globals.fog_color.rgb * f);
    }

    let fog2_is_slab = fog2_active && globals.fog2_extra.x > 0.5;
    if (fog_is_slab && fog2_is_slab) {
        let swap_order = globals.fog2_params.z > fog_height;
        let h_top = select(fog_height, globals.fog2_params.z, swap_order);
        let h_bot = select(globals.fog2_params.z, fog_height, swap_order);
        let top_start = select(fog_start, globals.fog2_params.x, swap_order);
        let top_dens  = select(fog_density, globals.fog2_params.y, swap_order);
        let top_ext   = select(fog_extinction, globals.fog2_extra.y, swap_order);
        let top_col   = select(globals.fog_color.rgb, globals.fog2_color_max.rgb, swap_order);
        let bot_start = select(globals.fog2_params.x, fog_start, swap_order);
        let bot_dens  = select(globals.fog2_params.y, fog_density, swap_order);
        let bot_ext   = select(globals.fog2_extra.y, fog_extinction, swap_order);
        let bot_col   = select(globals.fog2_color_max.rgb, globals.fog_color.rgb, swap_order);

        let t_top = eval_classic_slab_transmittance(eye_z, dz, z_view, h_bot, h_top, top_start, top_dens, top_ext);
        let t_bot = eval_classic_slab_transmittance(eye_z, dz, z_view, SLAB_BOTTOM_Z, h_bot, bot_start, bot_dens, bot_ext);
        let t_total = t_top * t_bot;
        var insc = vec3<f32>(0.0);
        if (eye_z >= h_bot) {
            insc = INV_LN2 * ((1.0 - t_top) * top_col + t_top * (1.0 - t_bot) * bot_col);
        } else {
            insc = INV_LN2 * ((1.0 - t_bot) * bot_col + t_bot * (1.0 - t_top) * top_col);
        }
        return CombinedFog(t_total, insc);
    }

    let raw_ue3_exp = globals.raw_sky_upper.w > 0.5;
    var t_total = 1.0;
    var insc = vec3<f32>(0.0);
    if (fog_max > 0.0 && fog_density > 0.0) {
        if (fog_is_slab) {
            let t0 = eval_classic_slab_transmittance(
                eye_z, dz, z_view, SLAB_BOTTOM_Z, fog_height, fog_start, fog_density, fog_extinction,
            );
            t_total = t0;
            insc = INV_LN2 * (1.0 - t0) * globals.fog_color.rgb;
        } else {
            let t0 = eval_exp_fog_transmittance(
                eye_z, dz, euclid_dist, fog_start, fog_density, fog_height, fog_falloff, fog_max, raw_ue3_exp,
            );
            t_total = t0;
            insc = (1.0 - t0) * globals.fog_color.rgb;
        }
    }
    if (fog2_active) {
        var t1 = 1.0;
        var insc1 = vec3<f32>(0.0);
        if (fog2_is_slab) {
            t1 = eval_classic_slab_transmittance(
                eye_z,
                dz,
                z_view,
                SLAB_BOTTOM_Z,
                globals.fog2_params.z,
                globals.fog2_params.x,
                globals.fog2_params.y,
                globals.fog2_extra.y,
            );
            insc1 = INV_LN2 * (1.0 - t1) * globals.fog2_color_max.rgb;
        } else {
            t1 = eval_exp_fog_transmittance(
                eye_z,
                dz,
                euclid_dist,
                globals.fog2_params.x,
                globals.fog2_params.y,
                globals.fog2_params.z,
                globals.fog2_params.w,
                fog2_max,
                raw_ue3_exp,
            );
            insc1 = (1.0 - t1) * globals.fog2_color_max.rgb;
        }
        insc = insc + t_total * insc1;
        t_total = t_total * t1;
    }
    return CombinedFog(t_total, insc);
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Every texture sample and screen-space derivative first, in uniform control flow.
    let texel = textureSample(colour, colour_sampler, in.uv);
    let sky_col = select(material.sky.x, globals.fog2_extra.z, globals.fog2_extra.w > 0.5);
    let u_tod = fract(sky_col);
    let sky_t = globals.celestial_b.z;
    // Exact Mat_SkyTimeOfDay_Master texture lookups (hoisted for strict WGSL uniformity).
    let sky_ctrl = textureSample(colour, strip_sampler, vec2<f32>(u_tod, 0.005)).rgb;
    let v_raw = 1.5 * in.uv.y - 0.5;
    let v_sky = select(0.01, clamp(v_raw, 0.0, 1.0), v_raw >= 0.01);
    let sky_t0 = textureSample(colour, strip_sampler, vec2<f32>(u_tod, v_sky)).rgb;
    let sky_tu = textureSample(colour, strip_sampler, vec2<f32>(fract(u_tod + 0.01), v_sky)).rgb;
    let sky_tv = textureSample(colour, strip_sampler, vec2<f32>(u_tod, min(v_sky + 0.02, 1.0))).rgb;
    let is_menumap_sky = material.flags.x > 0.5 && material.flags.z > 0.5;
    let sky_spot_v = select(in.uv.y + 0.06, clamp(in.uv.y + 0.06, 0.002, 0.998), is_menumap_sky);
    let sky_spot_tex = textureSample(data, colour_sampler, vec2<f32>(in.uv.x - 0.15, sky_spot_v));
    let sky_occ_tex = textureSample(data, colour_sampler, vec2<f32>(in.uv.x, sky_spot_v));
    let uv_hor_v_raw = 1.7 * in.uv.y - 0.7;
    let uv_hor = vec2<f32>(
        2.0 * in.uv.x + fract(0.002 * sky_t),
        select(uv_hor_v_raw, clamp(uv_hor_v_raw, 0.002, 0.998), is_menumap_sky),
    );
    let sky_hor_tex = textureSample(data, colour_sampler, uv_hor);
    let u1_sky = vec2<f32>(in.light_uv.y, in.light_uv.x);
    let star_theta = 0.015 * sky_t;
    let star_c = cos(star_theta);
    let star_s = sin(star_theta);
    let star_p = u1_sky * 10.0 - vec2<f32>(0.5);
    let u1_rot = vec2<f32>(star_c * star_p.x - star_s * star_p.y, star_s * star_p.x + star_c * star_p.y) + vec2<f32>(0.5);
    let mask_rot_g = textureSample(emissive_map, colour_sampler, u1_rot).g;
    let mask_15_r = textureSample(emissive_map, colour_sampler, u1_sky * 15.0).r;
    let mask_1_b = textureSample(emissive_map, colour_sampler, u1_sky).b;
    let mask_cap1_g = textureSample(emissive_map, colour_sampler, u1_sky * 3.0 + vec2<f32>(fract(0.01 * sky_t), 0.0)).g;
    let mask_cap2_g = textureSample(emissive_map, colour_sampler, u1_sky * 0.875 + vec2<f32>(fract(0.004 * sky_t), 0.0)).g;

    let data_texel = textureSample(data, colour_sampler, in.uv);
    let mw_v = fract(in.uv.y);
    let mw_mask_top = textureSample(data, colour_sampler, vec2<f32>(in.uv.x, 0.5 * mw_v)).rgb;
    let mw_mask_bot = textureSample(data, colour_sampler, vec2<f32>(in.uv.x, 0.5 * mw_v + 0.5)).rgb;
    let rocks_snow_tex = textureSample(data, colour_sampler, in.world_pos.xy * material.ext0.x).rgb;
    let rocks_noise_tex = textureSample(specular_map, colour_sampler, in.world_pos.xy * material.ext0.y);
    let igloo_snow_tex = textureSample(data, colour_sampler, in.uv * material.ext0.xy).rgb;
    let cloud = data_texel.r;
    let normal_texel = textureSample(normal_map, colour_sampler, in.uv).xyz;
    let emissive_texel = textureSample(emissive_map, colour_sampler, in.uv).rgb;
    let specular_texel = textureSample(specular_map, colour_sampler, in.uv).rgb;
    let coefficient_0 = textureSample(light_map_0, light_sampler, in.light_uv * in.l0.xy + in.l0.zw).rgb;
    let coefficient_1 = textureSample(light_map_1, light_sampler, in.light_uv * in.l0.xy + in.l0.zw).rgb;
    let shadow_texel = textureSample(shadow_map, light_sampler, in.light_uv * in.l1.xy + in.l1.zw).r;
    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);

    if (material.flags.x > 0.5) {
        // Exact BL2 `Mat_SkyTimeOfDay_Master` (`basepass_fog_sky_spec.md` §5.3):
        // 1. Control row v = 0.005 -> (k_r = day cloud weight, k_g = star weight, k_b = sun-spot weight).
        let k_r = sky_ctrl.r;
        let k_g = sky_ctrl.g;
        let k_b = sky_ctrl.b;
        // 2. 3-tap blurred sky gradient multiplied by Horizion_track_color_multiplier (0.20109).
        let horiz_mult = select(0.20109, globals.celestial_b.w, globals.celestial_b.w > 0.0);
        let c_grad = (0.25 * sky_t0 + 0.25 * sky_tu + 0.50 * sky_tv) * horiz_mult;
        // 3. Sun spot (multiplicative glow via clouds.b * Sun_spot_brightness * k_b).
        let sun_spot_b = select(2.0, globals.sky_mat_params.z, globals.sky_mat_params.z > 0.0);
        let s_spot = sky_spot_tex.b * sun_spot_b * k_b;
        var s_col = c_grad * (1.0 + s_spot);
        // 4. Transposed-UV1 rotating starfield from `Masks` (`Sky_Multi2`) occluded by clouds.b.
        let has_masks = material.specular.w > 0.5;
        if (has_masks) {
            let m_star = 3.0 * mask_rot_g * mask_15_r * mask_1_b;
            let o_cloud = 1.0 - clamp(3.0 * sky_occ_tex.b, 0.0, 1.0);
            s_col = s_col + vec3<f32>(m_star * o_cloud * k_g);
        }
        // 5. Additive horizon clouds + zenith cloud cap scaled by `p_CouldBrightness`.
        let c_hor = mix(sky_hor_tex.g, sky_hor_tex.r, k_r);
        let cap_op = select(material.sky.w, globals.sky_mat_params.w, globals.sky_mat_params.w > 0.0);
        let c_cap = select(0.0, mask_cap1_g * mask_cap2_g * mask_1_b * cap_op, has_masks);
        let base_cloud_b = select(material.sky.z, globals.sky_mat_params.y, globals.sky_mat_params.y >= 0.0);
        let cloud_scale = select(1.0, clamp(globals.celestial_b.x, 0.0, 4.0), globals.celestial_b.x > 0.0);
        let eff_cloud_b = base_cloud_b * cloud_scale;
        s_col = s_col + vec3<f32>((c_hor + k_r * c_cap) * eff_cloud_b);
        // 6. Scale by Matinee `sky_brightness` and clamp to HDR ceiling 4.0.
        let sky_b = select(material.sky.y, globals.sky_mat_params.x, globals.sky_mat_params.x > 0.0);
        var sky_rgb = min(s_col * sky_b, vec3<f32>(4.0));

        // Optional procedural celestial fallback only when BorealisMesh / Masks are absent or live-overridden.
        let to_sky = in.world_pos - globals.camera_pos.xyz;
        let sky_len = length(to_sky);
        var ray_dir = vec3<f32>(1.0, 0.0, 0.0);
        if (sky_len > 1e-4) {
            ray_dir = to_sky / sky_len;
        }
        let sunlit_glow = clamp(globals.celestial_b.y, 0.0, 2.0);
        if (sunlit_glow > 0.05 && !(globals.sky_mat_params.z > 2.0)) {
            let sun_dir_len = length(globals.sun_dir.xyz);
            let sun_peak = max(globals.sun.r, max(globals.sun.g, globals.sun.b));
            if (sun_dir_len > 1e-4 && sun_peak > 1e-3 && ray_dir.z > -0.15) {
                let sun_dir = globals.sun_dir.xyz / sun_dir_len;
                let cos_sun = max(dot(ray_dir, sun_dir), 0.0);
                let cos_safe = max(cos_sun, 1e-6);
                let glare_boost = 1.0 + sunlit_glow * 1.10;
                let mie_wide = pow(cos_safe, 4.5) * 0.30 * sunlit_glow;
                let sun_halo = pow(cos_safe, 18.0) * 0.34 * glare_boost
                    + pow(cos_safe, 160.0) * 0.95 * glare_boost
                    + smoothstep(0.995, 0.9992, cos_sun) * 2.1 * glare_boost
                    + mie_wide;
                let horizon_gate = smoothstep(-0.12, 0.08, ray_dir.z);
                let sun_tint = clamp(globals.sun.rgb * globals.params.x, vec3<f32>(0.25), vec3<f32>(1.35));
                let glow_col = mix(vec3<f32>(0.90, 0.97, 1.0), sun_tint * vec3<f32>(1.08, 1.04, 0.96), 0.38);
                sky_rgb = min(sky_rgb + glow_col * (sun_halo * horizon_gate), vec3<f32>(4.0));
            }
        }
        let has_borealis = globals.cam_fwd_ctrl.w > 0.5;
        if (!has_borealis && globals.celestial_a.x > 1e-4) {
            sky_rgb = min(sky_rgb + eval_glacial_aurora(ray_dir, globals.celestial_a.x, globals.celestial_a.y), vec3<f32>(4.0));
        }
        if (!has_masks && globals.celestial_a.z > 1e-4) {
            sky_rgb = min(sky_rgb + eval_sky_starfield(ray_dir, globals.celestial_a.z, globals.celestial_a.w, clamp(cloud, 0.0, 1.0)), vec3<f32>(4.0));
        }
        if (globals.sky_tint.w > 0.5) {
            sky_rgb = sky_rgb * max(globals.sky_tint.rgb, vec3<f32>(0.0));
        }
        return vec4<f32>(sky_rgb, 1.0);
    }
    let mat_flags = u32(round(max(material.flags.y, 0.0)));
    let is_frozen_lake = (mat_flags & 1u) != 0u;
    let is_world_map = (mat_flags & 2u) != 0u;
    let is_mountain_distant = (mat_flags & 4u) != 0u;
    let is_master_world_vcolor = (mat_flags & 8u) != 0u;
    let is_grafitto_decal = (mat_flags & 16u) != 0u;
    let is_translucent_glass = (mat_flags & 32u) != 0u;
    let is_translucent_water = (mat_flags & 64u) != 0u;
    let is_frozen_ice_sheen = (mat_flags & 128u) != 0u;
    let is_borealis_aurora = (mat_flags & 256u) != 0u;
    let is_master_world_colorize = (mat_flags & 512u) != 0u;
    let is_master_rocks = (mat_flags & 1024u) != 0u;
    let is_master_igloo_walls = (mat_flags & 2048u) != 0u;
    let is_decal_spec = (mat_flags & 4096u) != 0u;
    let is_foliage_luma_mask = (mat_flags & 8192u) != 0u;

    // Exact BL2 `Master_ArauraBorealis` (`BorealisMesh` additive 3D sky ribbons; `basepass_fog_sky_spec.md` §5.2).
    if (is_borealis_aurora) {
        let len_n = length(in.normal);
        let unit_n = select(vec3<f32>(0.0, 0.0, 1.0), in.normal / len_n, len_n > 1e-6);
        let view_raw = globals.camera_pos.xyz - in.world_pos;
        let view_len = length(view_raw);
        let view_dir = select(vec3<f32>(0.0, 0.0, 1.0), view_raw / view_len, view_len > 1e-6);
        let v_ts = view_to_tangent_space(unit_n, view_dir, dp1, dp2, duv1, duv2);
        let v_z = abs(v_ts.z);
        let f_view = v_z * v_z;
        let color_c = vec3<f32>(0.05664, 0.0288, 0.9834);
        let color_b = vec3<f32>(0.4186, 0.006353, 0.9834);
        let c_top = mix(color_c, color_b, abs(sin(sky_t * 0.15708)));
        let c_aurora = mix(vec3<f32>(0.0, 1.0, 0.0), c_top, clamp(1.5 * in.uv.x, 0.0, 1.0));
        let uv_caust = vec2<f32>(0.0008 * in.uv.x + fract(0.025 * sky_t), 0.5 * v_z + fract(0.0125 * sky_t));
        let c_caust = textureSampleLevel(data, colour_sampler, uv_caust, 0.0).r;
        let m_ribbon = 3.0 * texel.r;
        let enable_a = select(1.0, clamp(globals.celestial_a.x, 0.0, 2.0), globals.celestial_a.x >= 0.0);
        var a_rgb = min(c_aurora * (f_view * m_ribbon * c_caust * enable_a), vec3<f32>(4.0));
        if (globals.sdf_sky_ctrl.w > 0.5) {
            let to_frag = in.world_pos - globals.camera_pos.xyz;
            let euclid = length(to_frag);
            let z_view = max(dot(to_frag, globals.cam_fwd_ctrl.xyz), 0.0);
            let fog_res = eval_combined_height_fog(globals.camera_pos.z, in.world_pos.z, z_view, euclid);
            a_rgb = a_rgb * fog_res.transmittance;
        }
        return vec4<f32>(a_rgb, 1.0);
    }

    let base = texel * material.color;
    if (material.params.z > 0.5 && base.a < material.params.x) {
        discard;
    }
    if (is_foliage_luma_mask) {
        // `Foliage3TypeCombiner` (`Mati_MainMenuDeco` / `Mat_MainMenuDeadGrass`) stores leaf
        // cutouts against a black background in DXT1 opaque diffuse maps with a separate `_Alpha`
        // mask; discard the black cutout void so hillside shrubs render cleanly without black
        // rectangular cards (**UNVERIFIED**).
        let leaf_peak = max(texel.r, max(texel.g, texel.b));
        if (leaf_peak < 0.032) {
            discard;
        }
    }
    // Exact BL2 `BLEND_Modulate` decal evaluation (`basepass_fog_sky_spec.md` §3.2):
    // out_rgb = 1.0 + T_fog^2 * min(C_mod - 1.0, 3.0) with per-material channel transforms
    // (`DMat_WallConcrete_02` RGB, `DMat_StainedFloor` B, `DMat_Grunge_03` G neutral-lerp,
    // `DMat_GrafittoBurrito` RGB + Brightness).
    if (is_decal_spec && material.params.w >= 2.5) {
        let mode_id = i32(round(material.ext0.x));
        var c_mod = texel.rgb;
        if (mode_id == 1) {
            c_mod = vec3<f32>(texel.b);
        } else if (mode_id == 2) {
            let nl = vec3<f32>(material.ext0.z, material.ext0.w, material.ext1.x);
            c_mod = mix(vec3<f32>(texel.g), vec3<f32>(1.0), nl);
        } else if (mode_id == 3) {
            c_mod = min(texel.rgb + vec3<f32>(material.ext0.y), vec3<f32>(1.0));
        }
        var t_fog = 1.0;
        let allow_fog_d = material.sky.w < 0.5;
        let fog_max_d = clamp(globals.sky_upper.w, 0.0, 1.0);
        let fog2_max_d = clamp(globals.fog2_color_max.w, 0.0, 1.0);
        if (globals.sdf_sky_ctrl.w > 0.5 && allow_fog_d && (fog_max_d > 0.0 || fog2_max_d > 0.0)) {
            let to_frag_d = in.world_pos - globals.camera_pos.xyz;
            let euclid_d = length(to_frag_d);
            let z_view_d = max(dot(to_frag_d, globals.cam_fwd_ctrl.xyz), 0.0);
            t_fog = eval_combined_height_fog(globals.camera_pos.z, in.world_pos.z, z_view_d, euclid_d).transmittance;
        }
        let mod_out = vec3<f32>(1.0) + (t_fog * t_fog) * min(c_mod - vec3<f32>(1.0), vec3<f32>(3.0));
        return vec4<f32>(max(mod_out, vec3<f32>(0.0)), 1.0);
    }
    var base_rgb = base.rgb;
    var out_alpha = base.a;
    if (is_decal_spec && material.params.w > 0.5 && material.params.w < 1.5) {
        let mode_id = i32(round(material.ext0.x));
        if (mode_id == 4) {
            base_rgb = texel.rgb * material.ext1.yzw;
            out_alpha = clamp(texel.r * material.ext0.y, 0.0, 1.0);
        } else if (mode_id == 5) {
            base_rgb = vec3<f32>(material.ext0.z, material.ext0.w, material.ext1.x);
            out_alpha = clamp(texel.r * material.ext0.y, 0.0, 1.0);
        }
    } else if (is_grafitto_decal) {
        // Allowlisted `Prop_Decals.DMat_GrafittoBurrito` inverse-luminance dark-ink graffiti decal
        // (`SANCTUARY_SCENE_IMPORT_GAPS.md` round 3: white-backed Modulate atlas converted to crisp
        // alpha-blended deep charcoal ink with tightened high-contrast edge ramp so sunlit walls do
        // not wash strokes out to olive-grey; UNVERIFIED).
        let tex_luma = dot(texel.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let raw_ink = clamp(1.0 - tex_luma, 0.0, 1.0);
        if (raw_ink < 0.035) {
            discard;
        }
        let ink_cov = smoothstep(0.035, 0.28, raw_ink) * 0.96;
        base_rgb = vec3<f32>(0.0025, 0.0032, 0.0045);
        out_alpha = ink_cov;
    } else if (is_world_map) {
        // 3-channel mask colorization for Roland's HQ holographic map table (`WorldMap_Comp` uploaded
        // linear: R = land/contours, G = coordinate grid, B = route markers over pale-cyan backing;
        // `world_map_mask_colorization_v2` palette; UNVERIFIED).
        let m_land = clamp(texel.r, 0.0, 1.0);
        let m_grid = clamp(texel.g, 0.0, 1.0);
        let m_mark = clamp(texel.b, 0.0, 1.0);
        let wm_bg = vec3<f32>(0.11, 0.38, 0.50);
        let wm_land = vec3<f32>(0.30, 0.72, 0.82);
        let wm_grid = vec3<f32>(0.004, 0.020, 0.028);
        let wm_mark = vec3<f32>(0.006, 0.030, 0.045);
        var wm_col = mix(wm_bg, wm_land, m_land);
        wm_col = mix(wm_col, wm_grid, m_grid);
        wm_col = mix(wm_col, wm_mark, m_mark);
        base_rgb = wm_col * 1.15;
    }
    var light = vec3<f32>(1.0, 1.0, 1.0);
    var spec_out = vec3<f32>(0.0, 0.0, 0.0);
    var lake_extra_emissive = vec3<f32>(0.0, 0.0, 0.0);
    if (material.params.y < 0.5 && !is_world_map && !is_grafitto_decal) {
        var n = in.normal;
        if (!front) {
            n = -n;
        }
        let len = length(n);
        var unit = vec3<f32>(0.0, 0.0, 1.0);
        if (len > 1e-6) {
            unit = n / len;
        }
        var shaded_n = unit;
        var n_tangent_z = 1.0;
        if (material.flags.z > 0.0 && !is_frozen_lake) {
            let map_xy = (normal_texel.xy * 2.0 - 1.0) * material.flags.z;
            let map_z = max(normal_texel.z * 2.0 - 1.0, 0.001);
            let n_ts = normalize(vec3<f32>(map_xy, map_z));
            n_tangent_z = clamp(n_ts.z, 0.0, 1.0);
            shaded_n = perturb_normal(unit, dp1, dp2, duv1, duv2, normal_texel, material.flags.z);
        }
        let view_raw = globals.camera_pos.xyz - in.world_pos;
        let view_len = length(view_raw);
        var view_dir = vec3<f32>(0.0, 0.0, 1.0);
        if (view_len > 1e-6) {
            view_dir = view_raw / view_len;
        }
        // Exact BL2 material specular: omit host-invented unmapped dielectric specular defaults
        // (`[0.12; 3]` from `DEFAULT_DIELECTRIC_SPECULAR_COLOR` and `[0.06; 3]` from `sw_specular = false`
        // in `material.rs`) so matte rocks, snow, and concrete keep zero specular (`basepass_fog_sky_spec.md` §1.5 & §2.1).
        let is_unmapped_default_spec = material.emissive.w < 0.5
            && (all(abs(material.specular.rgb - vec3<f32>(0.12, 0.12, 0.12)) < vec3<f32>(1e-4))
                || all(abs(material.specular.rgb - vec3<f32>(0.06, 0.06, 0.06)) < vec3<f32>(1e-4)));
        var spec_albedo = select(
            max(specular_texel * material.specular.rgb, vec3<f32>(0.0)),
            vec3<f32>(0.0),
            is_unmapped_default_spec || is_master_rocks || is_master_igloo_walls || is_master_world_colorize,
        );
        // Exact BL2 `Master_World` 3-zone stacked `p_Masks` colorizer (`basepass_fog_sky_spec.md` §2.2.4).
        if (is_master_world_colorize && material.ext2.w > 0.5) {
            let w_hi = clamp(mw_mask_top.r * material.ext0.w, 0.0, 1.0);
            let w_sh = clamp(mw_mask_top.g * material.ext1.w, 0.0, 1.0);
            let z_a = mix(mix(material.ext0.rgb, material.ext1.rgb, w_hi), material.ext2.rgb, w_sh);
            let z_b = mix(mix(material.ext3.rgb, material.ext4.rgb, w_hi), material.ext5.rgb, w_sh);
            let z_c = mix(mix(material.ext6.rgb, material.ext7.rgb, w_hi), material.ext8.rgb, w_sh);
            let t1 = mix(vec3<f32>(1.0), z_a, clamp(mw_mask_bot.r, 0.0, 1.0));
            let t2 = mix(t1, z_b, clamp(mw_mask_bot.g, 0.0, 1.0));
            let t3 = mix(t2, z_c, clamp(mw_mask_bot.b, 0.0, 1.0));
            base_rgb = base_rgb * t3;
        }
        // Exact BL2 `Master_IglooWalls` (`3.0 * IceBlocks_Dif * Snow_Dif(uv * scale) * p_DiffuseColor`; §2.3).
        if (is_master_igloo_walls) {
            let igloo_snow = select(vec3<f32>(1.0), igloo_snow_tex, material.ext0.w > 0.5);
            base_rgb = (material.ext0.z * texel.rgb) * igloo_snow * material.ext1.rgb;
        }
        // Exact BL2 `Master_Rocks` sharp upward snow-cap with world-XY planar UVs & triangle-wave noise (§2.1).
        if (is_master_rocks && material.ext1.w > 0.5) {
            let d_up = clamp(shaded_n.z * material.ext2.z, 0.0, 1.0);
            let m_base = select(0.0, clamp(pow(max(d_up, 1e-6), material.ext0.z) * material.ext0.w, 0.0, 1.0), d_up > 1e-6);
            let b_edge = 1.0 - abs(2.0 * m_base - 1.0);
            var n_val = 0.5;
            if (material.ext5.z > 0.5) {
                let ch = i32(round(material.ext2.w));
                if (ch == 0) {
                    n_val = rocks_noise_tex.r;
                } else if (ch == 1) {
                    n_val = rocks_noise_tex.g;
                } else if (ch == 3) {
                    n_val = rocks_noise_tex.a;
                } else {
                    n_val = rocks_noise_tex.b;
                }
            }
            let m_snow = clamp(m_base + b_edge * (n_val * material.ext3.x + material.ext3.y), 0.0, 1.0);
            let c_snow = select(material.ext1.rgb, rocks_snow_tex * material.ext1.rgb, material.ext5.y > 0.5);
            base_rgb = mix(base_rgb, c_snow, m_snow);
        }
        // Compiled `Prop_Glacier.Materials.Mat_FrozenLake` shader (`is_frozen_lake` on non-sky):
        // World-space multi-octave XY tiling (main 360 uu + rotated 145 uu detail) for deep parallax R
        // layer, top RGB layer, and world-tiled `Prop_Skybox.MoveMe.Ice_Nrm` normal perturbation,
        // expanded fracture/frost micro-contrast around the ~0.082 linear median, real
        // `OverrideVertexColors` shoreline snow mask, normal+glaze-modulated grazing Fresnel glints,
        // specular sheen variation, and `p_GlowColor` ice glow (UNVERIFIED live calibration).
        if (is_frozen_lake) {
            let w_scale_main = 1.0 / 360.0;
            let w_scale_det = 1.0 / 145.0;
            let w_pos_xy = in.world_pos.xy;
            let uv_main = w_pos_xy * w_scale_main + in.uv * 0.25;
            let rot_pos = vec2<f32>(
                w_pos_xy.x * 0.8660254 - w_pos_xy.y * 0.5,
                w_pos_xy.x * 0.5 + w_pos_xy.y * 0.8660254,
            );
            let uv_det = rot_pos * w_scale_det + vec2<f32>(0.37, 0.61);

            let dw1_main = dp1.xy * w_scale_main + duv1 * 0.25;
            let dw2_main = dp2.xy * w_scale_main + duv2 * 0.25;
            let dw1_det = vec2<f32>(
                dp1.x * 0.8660254 - dp1.y * 0.5,
                dp1.x * 0.5 + dp1.y * 0.8660254,
            ) * w_scale_det;
            let dw2_det = vec2<f32>(
                dp2.x * 0.8660254 - dp2.y * 0.5,
                dp2.x * 0.5 + dp2.y * 0.8660254,
            ) * w_scale_det;

            var snow_mask = 0.0;
            var vc_blue = 0.0;
            if (in.vcolor_flag > 0.5) {
                let noise = frozen_lake_noise(w_pos_xy * (1.0 / 1600.0) + in.uv * 0.5);
                // Soft height-lerp shoreline feathering (`C^1` smoothstep, minimum half-width 0.16):
                // keeps pure open ice (`vc.r == 0`) at exact 0.0 and full shoreline (`vc.r == 1`) at exact 1.0
                // while eliminating sharp 1-pixel rim steps when `vc.g` is small at the ice edge (UNVERIFIED).
                let h = noise * 0.70 + 0.15;
                let half_w = clamp(max(in.vcolor.g, 0.22) * 0.65, 0.16, 0.55);
                let center = mix(-half_w, 1.0 + half_w, in.vcolor.r);
                snow_mask = smoothstep(h - half_w, h + half_w, center);
                vc_blue = in.vcolor.b;
            }
            let ice_mask = 1.0 - snow_mask;

            if (material.flags.z > 0.0) {
                // World-tiled `Prop_Skybox.MoveMe.Ice_Nrm` across the large ice plate so faceted
                // glacial normal breakup drives specular glints and Fresnel reflection instead of
                // stretched UV0 [0..1] (UNVERIFIED live calibration).
                let nrm_main = textureSampleGrad(normal_map, colour_sampler, uv_main, dw1_main, dw2_main).xyz;
                let nrm_det = textureSampleGrad(normal_map, colour_sampler, uv_det, dw1_det, dw2_det).xyz;
                let xy_main = nrm_main.xy * 2.0 - 1.0;
                let xy_det_raw = nrm_det.xy * 2.0 - 1.0;
                // Rotate detail normal XY by -30 deg back into `uv_main` tangent basis.
                let xy_det = vec2<f32>(
                    xy_det_raw.x * 0.8660254 + xy_det_raw.y * 0.5,
                    -xy_det_raw.x * 0.5 + xy_det_raw.y * 0.8660254,
                );
                let nrm_strength = material.flags.z * mix(0.35, 1.45, ice_mask);
                let xy_comb = clamp((xy_main * 0.85 + xy_det * 0.55) * nrm_strength, vec2<f32>(-1.5), vec2<f32>(1.5));
                let z_comb = max(min(nrm_main.z, nrm_det.z) * 2.0 - 1.0, 0.18);
                let n_ts = normalize(vec3<f32>(xy_comb, z_comb));
                n_tangent_z = clamp(n_ts.z, 0.0, 1.0);
                let nrm_packed = n_ts * 0.5 + 0.5;
                // Scale `dw*_main` by 360.0 to avoid `max_sq <= 1e-8` underflow at close range while
                // keeping the exact same normalized world-space tangent/bitangent basis (UNVERIFIED).
                shaded_n = perturb_normal(unit, dp1, dp2, dw1_main * 360.0, dw2_main * 360.0, nrm_packed, 1.0);
            }

            let v_ts = view_to_tangent_space(unit, view_dir, dp1, dp2, dw1_main * 360.0, dw2_main * 360.0);
            let par_xy = clamp(v_ts.xy / max(v_ts.z, 0.35), vec2<f32>(-0.35), vec2<f32>(0.35));
            let uv_deep_main = uv_main - 0.14 * par_xy;
            let uv_deep_det = uv_det - 0.19 * vec2<f32>(
                par_xy.x * 0.8660254 - par_xy.y * 0.5,
                par_xy.x * 0.5 + par_xy.y * 0.8660254,
            );

            let ice_top_main = textureSampleGrad(colour, colour_sampler, uv_main, dw1_main, dw2_main).rgb;
            let ice_top_det = textureSampleGrad(colour, colour_sampler, uv_det, dw1_det, dw2_det).rgb;
            let ice_top = mix(ice_top_main, ice_top_det, 0.36);

            let deep_main_r = textureSampleGrad(colour, colour_sampler, uv_deep_main, dw1_main, dw2_main).r;
            let deep_det_r = textureSampleGrad(colour, colour_sampler, uv_deep_det, dw1_det, dw2_det).r;
            let ice_deep_r = mix(deep_main_r, deep_det_r, 0.36);

            let frost_cracks = frozen_lake_frost_detail(w_pos_xy);
            let frost_patch = frost_cracks.x;
            let crack_vein = frost_cracks.y;

            // Expand tight cooked `FrozenLake` linear R IQR (~0.066..0.109, median ~0.082) into deep
            // glacial fractures vs pale crystalline frost ridges; soft-compress only above 0.24 so
            // open ice stays cleanly below shoreline snow albedo (UNVERIFIED live calibration).
            let crack_contrast = clamp((ice_deep_r - 0.082) * 5.2 + 0.082, 0.008, 0.36);
            let deep_shaped = select(crack_contrast, 0.24 + (crack_contrast - 0.24) * 0.48, crack_contrast > 0.24);
            let top_contrast = clamp(
                (ice_top - vec3<f32>(0.082)) * 2.2 + vec3<f32>(0.082),
                vec3<f32>(0.008),
                vec3<f32>(0.55),
            );
            let raw_ice = mix(vec3<f32>(deep_shaped), top_contrast, 0.24);
            // Crisp icy crack & frost contrast from parallax depth delta + multi-octave texture variance (UNVERIFIED).
            let tex_crack = clamp(
                abs(ice_top_main.r - deep_main_r) * 5.0 + abs(ice_top_det.r - deep_det_r) * 3.0,
                0.0,
                0.48,
            );
            let frost_mod = 0.42 + 0.66 * frost_patch;
            // Add luminous crystalline icy cyan-white frost veins *after* dark-blue `material.color.rgb`
            // modulation so fractured ice cracks stay crisp under twilight lighting (UNVERIFIED).
            let crack_frost_tint =
                vec3<f32>(0.84, 0.94, 1.0) * ((crack_vein * 0.26 + tex_crack * 0.48) * 0.45);
            let ice_col = max(raw_ice * frost_mod * material.color.rgb + crack_frost_tint, vec3<f32>(0.008));

            let has_snow_col = dot(material.snow.rgb, material.snow.rgb) > 1e-6;
            let snow_base = select(vec3<f32>(0.32, 0.35, 0.38), material.snow.rgb, has_snow_col);
            let lake_grain = (sin(in.world_pos.x * 0.13) * sin(in.world_pos.y * 0.13)) * 0.035;
            let snow_col = max(snow_base * (1.0 + lake_grain), vec3<f32>(0.0));
            base_rgb = mix(ice_col, snow_col, snow_mask);
            // Smooth glazed dark ice carries crisp specular sheen; frosted patches, ridges, and shoreline
            // snow stay matte pale frost (UNVERIFIED).
            let frost_cover = clamp(
                frost_patch * 0.58 + crack_vein * 0.55 + smoothstep(0.10, 0.22, deep_shaped) * 0.45,
                0.0,
                1.0,
            );
            let glaze = clamp(1.0 - frost_cover, 0.0, 1.0);
            let ice_spec = max(spec_albedo, vec3<f32>(0.22, 0.26, 0.34)) * (0.20 + 1.35 * glaze);
            spec_albedo = mix(ice_spec, vec3<f32>(0.08, 0.08, 0.08), snow_mask * 0.75);
            // Grazing Fresnel sky-reflection modulated strictly by world-tiled `Ice_Nrm` perturbed
            // `ndotv` + `reflect_dir.z` and the glaze mask (zero uniform pedestal wash; UNVERIFIED).
            let lake_ndotv = clamp(dot(shaded_n, view_dir), 0.0, 1.0);
            let lake_one_minus_nv = 1.0 - lake_ndotv;
            let lake_reflect_dir = reflect(-view_dir, shaded_n);
            let sky_facet = smoothstep(0.05, 0.75, lake_reflect_dir.z);
            let lake_fresnel = clamp(pow(max(lake_one_minus_nv, 1e-6), 2.8) * 0.52 * sky_facet, 0.0, 0.55);
            let sky_refl = globals.sky_upper.rgb * globals.params.x * (lake_fresnel * (glaze * glaze) * ice_mask);
            let ice_glow = vec3<f32>(0.0792, 0.1801, 0.2431) * (vc_blue * ice_mask);
            lake_extra_emissive = sky_refl + ice_glow;
        } else if (is_mountain_distant) {
            // Distant skybox mountain rock/snow blend (`SkyboxMountain_Dif` in `colour`,
            // `SkyboxMountainSnow_Dif` in `data`): steep cliff faces preserve craggy rock while
            // upward-facing ridges and snow caps blend smoothly to snow (UNVERIFIED).
            let up = clamp(shaded_n.z, 0.0, 1.0);
            let ridge_noise = sin(in.world_pos.x * 0.0011 + in.world_pos.y * 0.0009) * 0.08;
            let up_slope = smoothstep(0.28, 0.72, up + ridge_noise);
            let snow_tex_luma = dot(data_texel.rgb, vec3<f32>(0.299, 0.587, 0.114));
            let rock_snow_mask = clamp(
                up_slope * (0.78 + 0.22 * smoothstep(0.35, 0.85, snow_tex_luma)),
                0.0,
                1.0,
            );
            let snow_rgb = data_texel.rgb * material.color.rgb;
            base_rgb = mix(base_rgb, snow_rgb, rock_snow_mask);
        } else if (material.snow.w > 0.0 && !is_master_rocks && !is_master_igloo_walls) {
            // World-up snow top-coating driven by cooked sw_EnableSnowOnTop / glacier snow-cap metadata
            // (zero effect when material.snow.w <= 0.0; UNVERIFIED host visual approximation).
            let snow_cov = clamp(material.snow.w, 0.0, 2.0);
            let up = clamp(shaded_n.z, 0.0, 1.0);
            let p_xy = in.world_pos.xy;
            let drift = (sin(p_xy.x * 0.023 + p_xy.y * 0.019) * cos(p_xy.x * 0.013 - p_xy.y * 0.027)) * 0.075
                + (sin(p_xy.x * 0.071 - p_xy.y * 0.059)) * 0.04;
            let grain = (sin(p_xy.x * 0.13) * sin(p_xy.y * 0.13)) * 0.045;
            let threshold = clamp(0.80 - 0.12 * (snow_cov - 1.0), 0.56, 0.86);
            let raw_mask = smoothstep(threshold, threshold + 0.16, up + drift);
            let base_luma = dot(base_rgb, vec3<f32>(0.299, 0.587, 0.114));
            let crevice_keep = mix(0.62, 1.0, smoothstep(0.015, 0.14, base_luma));
            let snow_mask = raw_mask * clamp(snow_cov, 0.0, 1.0) * 0.78 * crevice_keep;
            let snow_rgb = max(material.snow.rgb * (1.0 + grain), vec3<f32>(0.0));
            base_rgb = mix(base_rgb, snow_rgb, snow_mask);
            // Snow caps are matte (no invented snow specular; `basepass_fog_sky_spec.md` §2.1).
            spec_albedo = spec_albedo * (1.0 - snow_mask);
        }
        if (is_master_world_vcolor && !is_frozen_lake && in.vcolor_flag > 0.5) {
            // Subtle bounded `OverrideVertexColors` modulation on non-FrozenLake `Master_World` meshes
            // when per-instance vertex paint is present: exact identity at white `[1,1,1]`, bounded floor
            // `0.70` so channel-mask vertex paint never crushes geometry to black, zero effect when
            // `has_override_colors` is unset (UNVERIFIED host approximation).
            let vc_lin = pow(max(clamp(in.vcolor.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1e-6)), vec3<f32>(2.2));
            let vc_mod = mix(vec3<f32>(1.0), vc_lin, 0.30);
            base_rgb = base_rgb * vc_mod;
        }
        let reflect_dir = reflect(-view_dir, shaded_n);
        let spec_power = clamp(material.specular.w, 4.0, 128.0);
        let v_ts_lm = view_to_tangent_space(unit, view_dir, dp1, dp2, duv1, duv2);

        let has_lm = in.l2.w > 0.5;
        let sun_occluded = in.l3.w > 2.5 && in.l3.w < 3.5;
        // Exact compiled D3D9 quadratic SkyLight hemisphere (`basepass_fog_sky_spec.md` §1.4)
        // on lightmapped world geometry using raw cooked SkyLight; linear hemisphere for unlightmapped
        // movers/dynamic fallback (`LightMode::None`).
        let n_up = 0.5 * shaded_n.z + 0.5;
        let n_down = 0.5 - 0.5 * shaded_n.z;
        let w_up = n_up * n_up;
        let w_down = n_down * n_down;
        let sky_hemi_lm = w_up * globals.raw_sky_upper.rgb + w_down * globals.raw_sky_lower.rgb;
        var indirect = w_up * globals.sky_upper.rgb + w_down * globals.sky_lower.rgb;
        var l_spec_lm = vec3<f32>(0.0);
        let has_spec = max(spec_albedo.r, max(spec_albedo.g, spec_albedo.b)) > 1e-6;
        if (has_lm) {
            // Exact BL2 2-texture Time-of-Day directional lightmap (`basepass_fog_sky_spec.md` §1.2):
            // Diffuse:  (E0 + E1 * D_tod) * saturate(N_ts.z^2)
            // Specular: (E0 + E1 * S_tod) * pow(max(abs(V_ts.z), 1e-6), SpecPower) * SpecColor
            // Combined with raw SkyLight hemisphere at full weight 1.0 (§1.4).
            let lm_normal_weight = clamp(n_tangent_z * n_tangent_z, 0.0, 1.0);
            let spec_view_weight = select(0.0, pow(max(abs(v_ts_lm.z), 1e-6), spec_power), has_spec);
            var l_diff_lm = vec3<f32>(0.0);
            if (in.l2.w > 1.5) {
                let e0 = coefficient_0 * in.l2.xyz;
                let e1 = coefficient_1 * in.l3.xyz;
                l_diff_lm = (e0 + e1 * globals.lightmap_tint.rgb) * lm_normal_weight;
                if (has_spec) {
                    l_spec_lm = (e0 + e1 * globals.tod_spec_sdf.rgb) * spec_view_weight * spec_albedo;
                }
            } else {
                // Exact FDirectionalVertexLightMapPolicy (`basepass_fog_sky_spec.md` §1.2).
                let c0 = in.s0 * in.l2.xyz;
                let c1 = in.s1 * in.l3.xyz;
                let y0 = dot(c0, vec3<f32>(0.30, 0.59, 0.11));
                let y1 = dot(c1, vec3<f32>(0.30, 0.59, 0.11));
                let alpha_dom = clamp(y1 / max(y0 + y1, 1e-6), 0.0, 1.0);
                let v_rgb = c0 + c1;
                l_diff_lm = mix(v_rgb, v_rgb * globals.lightmap_tint.rgb, alpha_dom) * lm_normal_weight;
                if (has_spec) {
                    l_spec_lm = mix(v_rgb, v_rgb * globals.tod_spec_sdf.rgb, alpha_dom) * spec_view_weight * spec_albedo;
                }
            }
            indirect = l_diff_lm + sky_hemi_lm;
        }

        // Exact BL2 ShadowMap2D SDF decode: pow(saturate((d + P_x) * P_y), P_z),
        // non-SDF Factor ShadowMap2D, and per-vertex ShadowMap1D (`basepass_fog_sky_spec.md` §1.5).
        var visible = 1.0;
        if (in.l3.w > 3.5) {
            if (in.shadow_1d.y > 0.5) {
                visible = clamp(in.shadow_1d.x, 0.0, 1.0);
            }
        } else if (sun_occluded) {
            visible = 0.0;
        } else if (in.l3.w > 1.5) {
            let p_x = globals.sdf_sky_ctrl.x;
            let p_y = globals.sdf_sky_ctrl.y;
            let p_z = max(globals.tod_spec_sdf.w, 0.25);
            let s_lin = clamp((shadow_texel + p_x) * p_y, 0.0, 1.0);
            visible = select(0.0, pow(max(s_lin, 1e-6), p_z), s_lin > 0.0);
        } else if (in.l3.w > 0.5) {
            visible = shadow_texel;
        }

        // Exact BL2 pure unnormalized Phong direct directional light BRDF + real-time CSM shadows
        // (`basepass_fog_sky_spec.md` §1.5; zero Fresnel, zero energy normalization, zero arctic back-sun hack).
        var sun = vec3<f32>(0.0, 0.0, 0.0);
        var sun_spec = vec3<f32>(0.0, 0.0, 0.0);
        let sun_len = length(globals.sun_dir.xyz);
        let shadow_strength = clamp(globals.shadow_params.x, 0.0, 1.0);
        var rt_shadow = 1.0;
        if (sun_len > 1e-6) {
            let sun_dir = globals.sun_dir.xyz / sun_len;
            let sun_ndotl = dot(shaded_n, sun_dir);
            if (!sun_occluded && shadow_strength > 0.0 && globals.shadow_params.w > 0.5) {
                rt_shadow = sample_directional_shadow(in.world_pos, unit, sun_dir);
            }
            let rt_vis = mix(1.0, rt_shadow * rt_shadow, shadow_strength);
            visible = visible * rt_vis;
            if (sun_ndotl > 1e-6) {
                sun = globals.sun.rgb * sun_ndotl;
                if (visible > 0.0 && has_spec) {
                    let rdotl = dot(reflect_dir, sun_dir);
                    if (rdotl > 1e-6) {
                        sun_spec = globals.sun.rgb * (pow(max(rdotl, 1e-6), spec_power) * visible);
                    }
                }
            } else if (is_foliage_luma_mask) {
                // Two-sided Menumap foliage cards transmit warm sunlit wrap scatter through
                // back-lit leaves instead of collapsing to black silhouettes (strictly scoped to
                // `MATERIAL_FLAG_FOLIAGE_LUMA_MASK` so grates/fences/signs elsewhere stay exact;
                // **UNVERIFIED**).
                sun = globals.sun.rgb * (abs(sun_ndotl) * 0.42);
            }
            if (is_foliage_luma_mask) {
                // Prevent Menumap foliage cards from crushing to pitch-black when baked static
                // lightmaps are sparse or sun-occluded in open daylight (**UNVERIFIED**).
                let foliage_hemi = 0.65 * globals.raw_sky_upper.rgb + 0.35 * globals.raw_sky_lower.rgb;
                indirect = max(indirect, foliage_hemi * 0.85);
                visible = max(visible, 0.35);
                base_rgb = base_rgb * vec3<f32>(1.50, 1.42, 1.10);
            }
        }
        // Dynamic point and spot lights: exact quadratic radial falloff, squared spot cone, pure Phong specular.
        var dynamic_sum = vec3<f32>(0.0, 0.0, 0.0);
        var dynamic_spec = vec3<f32>(0.0, 0.0, 0.0);
        var static_sum = vec3<f32>(0.0, 0.0, 0.0);
        var static_spec = vec3<f32>(0.0, 0.0, 0.0);
        let light_count = min(dynamic_lights.count.x, 128u);
        if (light_count > 0u) {
            for (var i = 0u; i < light_count; i = i + 1u) {
                let dl = dynamic_lights.lights[i];
                let is_static_baked = dl.cone_params.z > 0.5;
                if (has_lm && is_static_baked) {
                    continue;
                }
                let to_light = dl.pos_inv_radius.xyz - in.world_pos;
                let dist_sq = dot(to_light, to_light);
                let inv_r = dl.pos_inv_radius.w;
                if (inv_r > 0.0 && dist_sq > 1e-8) {
                    let norm_d_sq = dist_sq * (inv_r * inv_r);
                    if (norm_d_sq < 1.0) {
                        let n_dot_to_light = dot(shaded_n, to_light);
                        if (n_dot_to_light > 0.0) {
                            let dist = sqrt(dist_sq);
                            let inv_dist = 1.0 / dist;
                            let l_dir = to_light * inv_dist;
                            let ndotl = n_dot_to_light * inv_dist;
                            var spot_atten = 1.0;
                            if (dl.color_kind.w > 0.5) {
                                let spot_dir_len = length(dl.dir_cos_outer.xyz);
                                if (spot_dir_len > 1e-6) {
                                    let spot_dir = dl.dir_cos_outer.xyz / spot_dir_len;
                                    let cos_theta = dot(l_dir, -spot_dir);
                                    let cos_outer = clamp(dl.dir_cos_outer.w, -1.0, 0.9999);
                                    if (cos_theta <= cos_outer) {
                                        spot_atten = 0.0;
                                    } else {
                                        let cos_inner = clamp(max(dl.cone_params.x, cos_outer + 1e-4), cos_outer + 1e-4, 1.0);
                                        let s = clamp((cos_theta - cos_outer) / max(cos_inner - cos_outer, 1e-4), 0.0, 1.0);
                                        spot_atten = s * s;
                                    }
                                } else {
                                    spot_atten = 0.0;
                                }
                            }
                            if (spot_atten > 0.0) {
                                let base_atten = 1.0 - clamp(norm_d_sq, 0.0, 1.0);
                                let falloff = clamp(dl.cone_params.y, 0.25, 16.0);
                                let atten = select(0.0, pow(max(base_atten, 1e-6), falloff) * spot_atten, base_atten > 0.0);
                                if (atten > 0.0) {
                                    let contrib = dl.color_kind.rgb * (ndotl * atten);
                                    if (is_static_baked) {
                                        static_sum = static_sum + contrib;
                                    } else {
                                        dynamic_sum = dynamic_sum + contrib;
                                    }
                                    if (atten > 0.02 && has_spec) {
                                        let rdotl = dot(reflect_dir, l_dir);
                                        if (rdotl > 1e-6) {
                                            let spec_lobe = pow(max(rdotl, 1e-6), spec_power);
                                            let spec_contrib = dl.color_kind.rgb * (spec_lobe * atten);
                                            if (is_static_baked) {
                                                static_spec = static_spec + spec_contrib;
                                            } else {
                                                dynamic_spec = dynamic_spec + spec_contrib;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let dyn_exposed = dynamic_sum * globals.params.x;
        let static_exposed = static_sum * (globals.params.x * 0.25);
        light = (indirect + sun * visible) * globals.params.x + dyn_exposed + static_exposed;
        spec_out = (spec_albedo * (sun_spec + dynamic_spec + static_spec * 0.25) + l_spec_lm) * globals.params.x;

        if (is_translucent_glass || is_translucent_water) {
            let ndotv_fw = clamp(dot(shaded_n, view_dir), 0.0, 1.0);
            let fres_pow = select(3.5, 3.0, is_translucent_water);
            let fres_term = pow(max(1.0 - ndotv_fw, 1e-6), fres_pow);
            let min_op = select(0.16, 0.24, is_translucent_water);
            let max_op = select(0.78, 0.84, is_translucent_water);
            let fres_alpha = clamp(mix(min_op, max_op, fres_term), 0.06, 0.88);
            if (out_alpha > 0.001) {
                out_alpha = clamp(out_alpha * fres_alpha, 0.06, 0.88);
            }
            let sky_glint = clamp(globals.sky_upper.rgb, vec3<f32>(0.08), vec3<f32>(0.75));
            let glint_tint = select(vec3<f32>(0.85, 0.92, 1.0), vec3<f32>(0.72, 0.86, 0.96), is_translucent_water);
            spec_out = spec_out + sky_glint * glint_tint * (fres_term * 0.28);
        } else if (is_frozen_ice_sheen && !is_frozen_lake) {
            let ndotv_ice = clamp(dot(shaded_n, view_dir), 0.0, 1.0);
            let ice_fres = pow(max(1.0 - ndotv_ice, 1e-6), 3.2);
            spec_out = spec_out + vec3<f32>(0.58, 0.76, 0.90) * (ice_fres * 0.16);
        }
    }
    // Exact BL2 BasePass linear output (no invented 0.36 luma soft-shoulder crush; HDR clamped to 4.0).
    let diffuse_lit = base_rgb * light;
    let raw_emissive = select(
        max(emissive_texel * material.emissive.rgb, vec3<f32>(0.0)),
        vec3<f32>(0.0),
        is_world_map || is_grafitto_decal,
    );
    var rgb = min(diffuse_lit + spec_out + raw_emissive + lake_extra_emissive, vec3<f32>(4.0));

    // Opaque & masked passes skip inline fog when fullscreen HeightFog Pass 4 runs after pre-fog EdgeApply;
    // blended passes (Translucent, Additive, Modulate) evaluate exact BL2 HeightFog inline when fog is enabled.
    let is_blended = material.params.w >= 0.5;
    let run_inline_fog = select(globals.sdf_sky_ctrl.z > 0.5, globals.sdf_sky_ctrl.w > 0.5, is_blended);
    let allow_fog = material.sky.w < 0.5;
    let fog_max = clamp(globals.sky_upper.w, 0.0, 1.0);
    let fog2_max = clamp(globals.fog2_color_max.w, 0.0, 1.0);
    if (run_inline_fog && allow_fog && (fog_max > 0.0 || fog2_max > 0.0)) {
        let to_frag = in.world_pos - globals.camera_pos.xyz;
        let euclid = length(to_frag);
        let z_view = max(dot(to_frag, globals.cam_fwd_ctrl.xyz), 0.0);
        let fog_res = eval_combined_height_fog(globals.camera_pos.z, in.world_pos.z, z_view, euclid);
        if (fog_res.transmittance < 0.99999) {
            if (material.params.w > 1.5 && material.params.w < 2.5) {
                rgb = rgb * fog_res.transmittance;
            } else if (material.params.w >= 2.5) {
                rgb = mix(vec3<f32>(1.0, 1.0, 1.0), rgb, fog_res.transmittance);
            } else {
                rgb = rgb * fog_res.transmittance + fog_res.inscatter;
            }
        }
    }
    if (material.params.w > 0.5 && material.params.w < 1.5) {
        return vec4<f32>(rgb, out_alpha);
    }
    return vec4<f32>(rgb, 1.0);
}

// Bounded additive dynamic point & spot light pass composited onto HDR SceneColor for SM3-rendered
// opaque/masked static batches (capped at 32 lights, exact UE3 quadratic radial falloff & squared
// spot cone, skipping `is_static_baked` lights on lightmapped instances; UNVERIFIED).
@fragment
fn fs_sm3_dynamic_lights(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (material.flags.x > 0.5 || material.params.y > 0.5) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let light_count = min(dynamic_lights.count.x, 32u);
    if (light_count == 0u) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let texel = textureSample(colour, colour_sampler, in.uv);
    let nrm_texel = textureSample(normal_map, colour_sampler, in.uv);
    let spec_texel = textureSample(specular_map, colour_sampler, in.uv);
    if (material.params.z > 0.5 && texel.a < material.params.x) {
        discard;
    }
    let base_rgb = texel.rgb * material.color.rgb;
    var n = in.normal;
    if (!front) {
        n = -n;
    }
    let len = length(n);
    var unit = vec3<f32>(0.0, 0.0, 1.0);
    if (len > 1e-6) {
        unit = n / len;
    }
    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    var shaded_n = unit;
    if (material.flags.z > 0.5 && len > 1e-6) {
        shaded_n = perturb_normal(unit, dp1, dp2, duv1, duv2, nrm_texel.rgb, material.flags.z);
    }
    let view_raw = globals.camera_pos.xyz - in.world_pos;
    let view_len = length(view_raw);
    let view_dir = select(vec3<f32>(0.0, 0.0, 1.0), view_raw / max(view_len, 1e-6), view_len > 1e-6);
    let reflect_dir = reflect(-view_dir, shaded_n);
    let has_lm = in.l2.w > 0.5;
    let spec_power = clamp(material.specular.w, 4.0, 128.0);
    let spec_albedo = select(material.specular.rgb, material.specular.rgb * spec_texel.rgb, material.emissive.w > 0.5);
    let has_spec = (spec_albedo.r + spec_albedo.g + spec_albedo.b) > 1e-4;

    var dynamic_sum = vec3<f32>(0.0);
    var dynamic_spec = vec3<f32>(0.0);
    var static_sum = vec3<f32>(0.0);
    var static_spec = vec3<f32>(0.0);
    for (var i = 0u; i < light_count; i = i + 1u) {
        let dl = dynamic_lights.lights[i];
        let is_static_baked = dl.cone_params.z > 0.5;
        if (has_lm && is_static_baked) {
            continue;
        }
        let to_light = dl.pos_inv_radius.xyz - in.world_pos;
        let dist_sq = dot(to_light, to_light);
        let inv_r = dl.pos_inv_radius.w;
        if (inv_r > 0.0 && dist_sq > 1e-8) {
            let norm_d_sq = dist_sq * (inv_r * inv_r);
            if (norm_d_sq < 1.0) {
                let n_dot_to_light = dot(shaded_n, to_light);
                if (n_dot_to_light > 0.0) {
                    let inv_dist = inverseSqrt(dist_sq);
                    let l_dir = to_light * inv_dist;
                    let ndotl = n_dot_to_light * inv_dist;
                    var spot_atten = 1.0;
                    if (dl.color_kind.w > 0.5) {
                        let spot_dir_len = length(dl.dir_cos_outer.xyz);
                        if (spot_dir_len > 1e-6) {
                            let spot_dir = dl.dir_cos_outer.xyz / spot_dir_len;
                            let cos_theta = dot(l_dir, -spot_dir);
                            let cos_outer = clamp(dl.dir_cos_outer.w, -1.0, 0.9999);
                            if (cos_theta <= cos_outer) {
                                spot_atten = 0.0;
                            } else {
                                let cos_inner = clamp(max(dl.cone_params.x, cos_outer + 1e-4), cos_outer + 1e-4, 1.0);
                                let s = clamp((cos_theta - cos_outer) / max(cos_inner - cos_outer, 1e-4), 0.0, 1.0);
                                spot_atten = s * s;
                            }
                        } else {
                            spot_atten = 0.0;
                        }
                    }
                    if (spot_atten > 0.0) {
                        let base_atten = 1.0 - clamp(norm_d_sq, 0.0, 1.0);
                        let falloff = clamp(dl.cone_params.y, 0.25, 16.0);
                        let atten = select(0.0, pow(max(base_atten, 1e-6), falloff) * spot_atten, base_atten > 0.0);
                        if (atten > 0.0) {
                            let contrib = dl.color_kind.rgb * (ndotl * atten);
                            if (is_static_baked) {
                                static_sum = static_sum + contrib;
                            } else {
                                dynamic_sum = dynamic_sum + contrib;
                            }
                            if (atten > 0.02 && has_spec) {
                                let rdotl = dot(reflect_dir, l_dir);
                                if (rdotl > 1e-6) {
                                    let sp = dl.color_kind.rgb * (pow(max(rdotl, 1e-6), spec_power) * atten);
                                    if (is_static_baked) {
                                        static_spec = static_spec + sp;
                                    } else {
                                        dynamic_spec = dynamic_spec + sp;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let exp_s = globals.params.x;
    let diffuse_add = base_rgb * (dynamic_sum * exp_s + static_sum * (exp_s * 0.25));
    let spec_add = spec_albedo * (dynamic_spec + static_spec * 0.25) * exp_s;
    return vec4<f32>(min(diffuse_add + spec_add, vec3<f32>(4.0)), 0.0);
}
"#;

/// The 16 floats of a matrix, column by column.
fn matrix_bytes(m: &Mat4, out: &mut Vec<u8>) {
    for v in m.cols.iter().flatten() {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// One instance as the instance buffer holds it ([`INSTANCE_BYTES`]).
/// `light`/`shadow` false drop the instance's light map or shadow map (their textures did not decode).
fn instance_bytes(i: &Instance, light: bool, shadow: bool, out: &mut Vec<u8>) {
    matrix_bytes(&i.world, out);
    for col in &i.normal {
        for v in col.iter().chain(&[0.0]) {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    let l = &i.light;
    let mode = match l.mode {
        LightMode::Texture if light => 2.0,
        LightMode::Vertex if light => 1.0,
        _ => 0.0f32,
    };
    let shadowed = match l.shadow {
        ShadowMode::Vertex => 4.0,
        ShadowMode::Occluded => 3.0,
        ShadowMode::DistanceField if shadow => 2.0,
        ShadowMode::Factor if shadow => 1.0,
        _ => 0.0f32,
    };
    let (mode, shadowed) = ([mode], [shadowed]);
    let values = l
        .lightmap_rect
        .iter()
        .chain(&l.shadow_rect)
        .chain(&l.scales[0])
        .chain(&mode)
        .chain(&l.scales[1])
        .chain(&shadowed);
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Whether captured bytes of `format` come in RGBA order (`Some(false)`), BGRA order (`Some(true)`), or are a format
/// the capture does not convert (`None`).
pub fn capture_order(format: wgpu::TextureFormat) -> Option<bool> {
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => Some(false),
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => Some(true),
        _ => None,
    }
}

/// Whether `format` is supported as a world scene render-pass colour attachment (8-bit RGBA/BGRA or HDR `Rgba16Float`).
pub fn supports_scene_target(format: wgpu::TextureFormat) -> bool {
    capture_order(format).is_some() || format == SCENE_HDR_FORMAT
}

/// Sanitizes a linear RGB triple: falls back to `default` if any component is non-finite or negative.
fn sanitize_rgb(rgb: [f32; 3], default: [f32; 3]) -> [f32; 3] {
    if rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        rgb
    } else {
        default
    }
}

/// Sanitizes an optional cooked `RimShader_Color` into finite non-negative `[0.0..=4.0]` linear RGB,
/// returning `None` if any component is non-finite or all components are near zero.
pub(crate) fn sanitize_rim_color(rgb: [f32; 3]) -> Option<[f32; 3]> {
    if !rgb.iter().all(|c| c.is_finite()) {
        return None;
    }
    let clamped = [
        rgb[0].clamp(0.0, 4.0),
        rgb[1].clamp(0.0, 4.0),
        rgb[2].clamp(0.0, 4.0),
    ];
    (clamped[0].max(clamped[1]).max(clamped[2]) > 1e-4).then_some(clamped)
}

/// Legacy chromaticity heuristic retained only for unit-test comparison; production BasePass
/// lighting uses exact `Sun::dominant_lightmap_tod()` (`D_tod` / `S_tod`).
#[cfg(test)]
fn compute_daynight_lightmap_tint(sun_light: [f32; 3], sky_upper: [f32; 3]) -> ([f32; 3], f32) {
    let combined = [0, 1, 2].map(|k| {
        let s = if sun_light[k].is_finite() { sun_light[k].max(0.0) } else { 0.0 };
        let u = if sky_upper[k].is_finite() { sky_upper[k].max(0.0) } else { 0.0 };
        s + u
    });
    let peak = combined[0].max(combined[1]).max(combined[2]);
    if !peak.is_finite() || peak <= 1e-4 {
        return ([1.0, 1.0, 1.0], 0.0);
    }
    let chroma = combined.map(|c| (c / peak).clamp(0.0, 1.0));
    let cool_excess = (chroma[2] - chroma[0]).clamp(0.0, 1.0);
    // Preserve full dynamic range on the dominant channel while pulling neutral baked indirect
    // lightmaps toward the live twilight chromaticity, keeping R >= 0.38 and G >= 0.66 with
    // neutral energy_scale on blue so twilight sky shifts from purple-blue to crisp arctic
    // cerulean-cyan and shadowed indoor walls stay neutral slate-steel (UNVERIFIED).
    let energy_scale = 1.0 - 0.14 * cool_excess;
    let tint = [
        ((0.38 + 0.62 * chroma[0]) * energy_scale).clamp(0.38, 1.0),
        ((0.66 + 0.34 * chroma[1]) * energy_scale).clamp(0.66, 1.0),
        ((0.05 + 0.95 * chroma[2]) * energy_scale).clamp(0.05, 1.0),
    ];
    let sky_twilight = (cool_excess * 0.88).clamp(0.0, 1.0);
    (tint, sky_twilight)
}

/// Packs vertex buffer 2 (`VERTEX_LIGHT_BYTES = 16` per vertex: `[s0_bgra, s1_bgra, override_bgra, flags_and_shadow1d]`)
/// directly into `out` (whose length must equal `count * 16`).
/// `flags_and_shadow1d` packs bit 0 = `has_vcolor`, bit 1 = `has_shadow_1d`, bits 16..31 = 16-bit `ShadowMap1D`.
fn pack_vertex_light_stream_with_shadow_into(
    samples: Option<&[[u8; 8]]>,
    override_colors: Option<&[[u8; 4]]>,
    shadow_1d: Option<&[f32]>,
    out: &mut [u8],
) {
    for (i, dst) in out.chunks_exact_mut(VERTEX_LIGHT_BYTES as usize).enumerate() {
        let s = samples.and_then(|arr| arr.get(i)).copied().unwrap_or([0u8; 8]);
        let (ov, mut word) = match override_colors.and_then(|arr| arr.get(i)) {
            Some(&bgra) => (bgra, 1u32),
            None => ([255u8, 255, 255, 255], 0u32),
        };
        if let Some(&vis_raw) = shadow_1d.and_then(|arr| arr.get(i)) {
            let vis = if vis_raw.is_finite() { vis_raw.clamp(0.0, 1.0) } else { 1.0 };
            let q16 = (vis * 65535.0).round() as u32;
            word |= 2u32 | (q16 << 16);
        }
        dst[0..8].copy_from_slice(&s);
        dst[8..12].copy_from_slice(&ov);
        dst[12..16].copy_from_slice(&word.to_le_bytes());
    }
}

/// Packs vertex buffer 2 (`VERTEX_LIGHT_BYTES = 16` per vertex: `[s0_bgra, s1_bgra, override_bgra, has_vcolor]`)
/// directly into `out` (whose length must equal `count * 16`).
#[cfg(test)]
fn pack_vertex_light_stream_into(
    samples: Option<&[[u8; 8]]>,
    override_colors: Option<&[[u8; 4]]>,
    out: &mut [u8],
) {
    pack_vertex_light_stream_with_shadow_into(samples, override_colors, None, out);
}

/// Packs vertex buffer 2 (`VERTEX_LIGHT_BYTES = 16` per vertex: `[s0_bgra, s1_bgra, override_bgra, has_vcolor]`)
/// whenever a [`crate::draw::LightingSlot`] carries per-vertex `FLightMap1D` samples and/or per-instance
/// `OverrideVertexColors`. Returns `None` when neither stream is present or both are empty.
#[cfg(test)]
fn pack_vertex_light_stream(
    samples: Option<&[[u8; 8]]>,
    override_colors: Option<&[[u8; 4]]>,
) -> Option<Vec<u8>> {
    let count = samples
        .map_or(0, |s| s.len())
        .max(override_colors.map_or(0, |c| c.len()));
    if count == 0 {
        return None;
    }
    let mut bytes = vec![0u8; count * (VERTEX_LIGHT_BYTES as usize)];
    pack_vertex_light_stream_into(samples, override_colors, &mut bytes);
    Some(bytes)
}

/// Packs one [`MeshData`]'s vertices directly into `out` (byte-identical to [`MeshData::vertex_bytes`]).
fn pack_mesh_vertices_into(mesh: &MeshData, out: &mut [u8]) {
    let tangents = crate::draw::compute_mesh_vertex_tangents(&mesh.vertices, &mesh.indices);
    for ((v, t), dst) in mesh
        .vertices
        .iter()
        .zip(tangents.iter())
        .zip(out.chunks_exact_mut(VERTEX_BYTES))
    {
        dst[0..4].copy_from_slice(&v.position[0].to_le_bytes());
        dst[4..8].copy_from_slice(&v.position[1].to_le_bytes());
        dst[8..12].copy_from_slice(&v.position[2].to_le_bytes());
        dst[12..16].copy_from_slice(&v.normal[0].to_le_bytes());
        dst[16..20].copy_from_slice(&v.normal[1].to_le_bytes());
        dst[20..24].copy_from_slice(&v.normal[2].to_le_bytes());
        dst[24..28].copy_from_slice(&v.uv[0].to_le_bytes());
        dst[28..32].copy_from_slice(&v.uv[1].to_le_bytes());
        dst[32..36].copy_from_slice(&v.lightmap_uv[0].to_le_bytes());
        dst[36..40].copy_from_slice(&v.lightmap_uv[1].to_le_bytes());
        dst[40..44].copy_from_slice(&t[0].to_le_bytes());
        dst[44..48].copy_from_slice(&t[1].to_le_bytes());
        dst[48..52].copy_from_slice(&t[2].to_le_bytes());
        dst[52..56].copy_from_slice(&t[3].to_le_bytes());
    }
}

/// Packs one [`MeshData`]'s little-endian `u32` indices directly into `out` (byte-identical to
/// [`MeshData::index_bytes`]).
fn pack_mesh_indices_into(mesh: &MeshData, out: &mut [u8]) {
    for (&idx, dst) in mesh.indices.iter().zip(out.chunks_exact_mut(4)) {
        dst.copy_from_slice(&idx.to_le_bytes());
    }
}

/// CPU mirror of the exact compiled D3D9 quadratic SkyLight hemisphere (`fs_main`):
/// `w_up = (0.5 * n.z + 0.5)^2`, `w_down = (0.5 - 0.5 * n.z)^2`.
#[cfg(test)]
fn eval_quadratic_skylight(nz: f32, sky_upper: [f32; 3], sky_lower: [f32; 3]) -> [f32; 3] {
    let n_up = 0.5 * nz + 0.5;
    let n_down = 0.5 - 0.5 * nz;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    [
        w_up * sky_upper[0] + w_down * sky_lower[0],
        w_up * sky_upper[1] + w_down * sky_lower[1],
        w_up * sky_upper[2] + w_down * sky_lower[2],
    ]
}

/// CPU mirror of the exact compiled BL2 directional lightmap equation (`fs_main`):
/// `lm = (c0_lin + c1_lin * lightmap_tint) * saturate(n_tangent_z^2)`.
#[cfg(test)]
fn eval_directional_lightmap(
    c0_lin: [f32; 3],
    c1_lin: [f32; 3],
    lightmap_tint: [f32; 3],
    n_tangent_z: f32,
) -> [f32; 3] {
    let w = (n_tangent_z * n_tangent_z).clamp(0.0, 1.0);
    [
        (c0_lin[0] + c1_lin[0] * lightmap_tint[0]) * w,
        (c0_lin[1] + c1_lin[1] * lightmap_tint[1]) * w,
        (c0_lin[2] + c1_lin[2] * lightmap_tint[2]) * w,
    ]
}

/// CPU mirror of the WGSL post-exposure twilight shaded-indoor slate-blue guard (`fs_main`) for
/// deterministic unit verification (**UNVERIFIED** host visual approximation).
#[cfg(test)]
fn apply_twilight_shadow_slate_guard(
    indirect: [f32; 3],
    lightmap_tint: [f32; 3],
    exposure: f32,
) -> [f32; 3] {
    apply_twilight_shadow_slate_guard_with_occlusion(indirect, lightmap_tint, exposure, false)
}

#[cfg(test)]
fn apply_twilight_shadow_slate_guard_with_occlusion(
    indirect: [f32; 3],
    lightmap_tint: [f32; 3],
    exposure: f32,
    sun_occluded: bool,
) -> [f32; 3] {
    apply_twilight_shadow_slate_guard_with_fog(indirect, lightmap_tint, exposure, sun_occluded, [0.0, 0.0, 0.0])
}

/// CPU mirror of the WGSL twilight/sunrise cyan-chromaticity slate guard (`fs_main`, **UNVERIFIED**).
#[cfg(test)]
fn apply_twilight_shadow_slate_guard_with_fog(
    indirect: [f32; 3],
    lightmap_tint: [f32; 3],
    exposure: f32,
    sun_occluded: bool,
    map_fog_color: [f32; 3],
) -> [f32; 3] {
    let map_hdr_blue_fog = smoothstep_f32(0.60, 1.40, map_fog_color[2] - map_fog_color[0].max(map_fog_color[1]));
    let tint_cool = (lightmap_tint[2] - lightmap_tint[0]).clamp(0.0, 1.0);
    let cyan_baked_occ = sun_occluded && map_hdr_blue_fog > 0.05 && indirect[2] > indirect[0] * 2.0;
    if !(tint_cool > 0.05 || cyan_baked_occ) || indirect[2] <= indirect[0] {
        return indirect;
    }
    let exp_ind = [indirect[0] * exposure, indirect[1] * exposure, indirect[2] * exposure];
    let ind_peak = exp_ind[0].max(exp_ind[1]).max(exp_ind[2]);
    let shade_w = 1.0 - smoothstep_f32(0.10, 0.24, ind_peak);
    let base_excess = (exp_ind[2] - exp_ind[1]) / ind_peak.max(1e-4)
        - if sun_occluded { 0.08 } else { 0.38 };
    let indigo_excess = smoothstep_f32(0.10, 0.34, base_excess);
    let guard_w = shade_w.max(indigo_excess).clamp(0.0, 1.0);
    if guard_w <= 0.0 {
        return indirect;
    }
    let min_r = indirect[2] * if sun_occluded { 0.66 } else { 0.40 };
    let safe_r = indirect[0].max(min_r);
    let min_g = safe_r + if sun_occluded { 0.55 } else { 0.80 } * (indirect[2] - safe_r);
    let safe_g = indirect[1].max(min_g);
    [
        indirect[0] + (safe_r - indirect[0]) * guard_w,
        indirect[1] + (safe_g - indirect[1]) * guard_w,
        indirect[2],
    ]
}

/// CPU mirror of the WGSL bounded indirect sky-hemisphere fill floor for `sun_occluded`
/// tunnel/archway surfaces on HDR-blue height-fog maps (`fs_main`, **UNVERIFIED**).
#[cfg(test)]
fn apply_sun_occluded_sky_fill_floor(
    indirect: [f32; 3],
    sky_hemi: [f32; 3],
    n_tangent_z: f32,
    sun_occluded: bool,
    map_fog_color: [f32; 3],
) -> [f32; 3] {
    let map_hdr_blue_fog = smoothstep_f32(0.60, 1.40, map_fog_color[2] - map_fog_color[0].max(map_fog_color[1]));
    if !sun_occluded || map_hdr_blue_fog <= 0.0 {
        return indirect;
    }
    let sky_hemi_luma = 0.299 * sky_hemi[0] + 0.587 * sky_hemi[1] + 0.114 * sky_hemi[2];
    let hemi_normal_mod = 0.55 + 0.45 * (n_tangent_z * n_tangent_z).clamp(0.0, 1.0);
    [0, 1, 2].map(|k| {
        let sky_neutral = sky_hemi[k] + (sky_hemi_luma - sky_hemi[k]) * 0.60;
        let fill_floor = (sky_neutral * 0.25).min(0.055) * hemi_normal_mod * map_hdr_blue_fog;
        indirect[k].max(fill_floor)
    })
}

/// CPU mirror of the WGSL near-range HDR-blue height-fog guard (`fs_main`), returning
/// `(fog_rgb, fog_factor, hdr_blue_fog, fog_guard)` (**UNVERIFIED** host guard).
#[cfg(test)]
fn eval_near_hdr_blue_fog_guard(
    twilight: f32,
    fog_color: [f32; 3],
    raw_fog_factor: f32,
    _exposure: f32,
    is_sun_occluded: bool,
) -> ([f32; 3], f32, f32, f32) {
    let tw = twilight.clamp(0.0, 1.0);
    let hdr_blue_fog = smoothstep_f32(0.60, 1.40, fog_color[2] - fog_color[0].max(fog_color[1]));
    let fog_guard = tw.max(hdr_blue_fog);
    let near_weight = fog_guard * (1.0 - smoothstep_f32(0.04, 0.22, raw_fog_factor));
    let blue_excess = (fog_color[2] - fog_color[0].max(fog_color[1]) * 1.15 - 0.55).max(0.0);
    let near_fog_rgb = [
        fog_color[0] * 0.80,
        fog_color[1] * 0.80,
        (fog_color[2] - blue_excess) * 0.95,
    ];
    let fog_rgb = [0, 1, 2].map(|k| fog_color[k] + (near_fog_rgb[k] - fog_color[k]) * near_weight);
    let atten = if is_sun_occluded { 1.0 + (0.08 - 1.0) * near_weight } else { 1.0 };
    (fog_rgb, raw_fog_factor * atten, hdr_blue_fog, fog_guard)
}

/// CPU mirror of the WGSL `vs_main` gamma-2.2 decode for per-vertex `FLightMap1D` `FColor` samples
/// (`R, G, B` bytes in `0..=255`; **UNVERIFIED** host visual approximation).
#[cfg(test)]
fn decode_flightmap1d_fcolor_linear(r: u8, g: u8, b: u8) -> [f32; 3] {
    [
        ow_core::num::pow_f32(f32::from(r) / 255.0, 2.2),
        ow_core::num::pow_f32(f32::from(g) / 255.0, 2.2),
        ow_core::num::pow_f32(f32::from(b) / 255.0, 2.2),
    ]
}

/// CPU mirror of the WGSL chroma-preserving diffuse highlight soft-shoulder (`fs_main`) for
/// deterministic unit verification (**UNVERIFIED** host visual approximation).
#[cfg(test)]
fn eval_diffuse_highlight_shoulder(diffuse_lit: [f32; 3]) -> [f32; 3] {
    let diff_luma = linear_luma(diffuse_lit);
    if diff_luma > 0.36 {
        let excess = diff_luma - 0.36;
        let shoulder = 0.36 + excess / (1.0 + excess / 0.12);
        let scale = shoulder / diff_luma;
        [diffuse_lit[0] * scale, diffuse_lit[1] * scale, diffuse_lit[2] * scale]
    } else {
        diffuse_lit
    }
}

/// Hermite smoothstep in `0.0..=1.0`.
fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !x.is_finite() || edge1 <= edge0 {
        return 0.0;
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Normalizes a sky `Time_of_Day` value into the `[0.0, 1.0]` strip column coordinate (`t mod 256 / 256`).
fn normalize_sky_time_column(time_of_day: f32) -> Option<f32> {
    if !time_of_day.is_finite() {
        return None;
    }
    let wrapped = time_of_day.rem_euclid(SKY_TIME_AXIS);
    let col = (wrapped / SKY_TIME_AXIS).clamp(0.0, 1.0);
    col.is_finite().then_some(col)
}

/// Pass-isolation debug mode for 1:1 comparison against `ORACLE-LIVE-3` captures
/// (`*_final.png`, `*_nooutline.png`, `*_nopost.png`, `*_nofog_nopost.png`,
/// `*_nodshadow_nofog_nopost.png`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugPassMode {
    /// Full pipeline: directional sun shadows, BasePass/DynamicLights, pre-fog `EdgeApply`,
    /// fullscreen `HeightFog`, translucency/sky, and `UberPostProcess` resolve.
    #[default]
    Final,
    /// Disables pre-fog `EdgeApply` comic ink outlines while preserving shadows, fog, and post-process.
    NoOutline,
    /// Disables `EdgeApply` and `UberPostProcess` (linear HDR passthrough) while preserving shadows and fog.
    NoPost,
    /// Disables `HeightFog`, `EdgeApply`, and `UberPostProcess` while preserving directional shadows.
    NoFogNoPost,
    /// Disables directional shadow maps, `HeightFog`, `EdgeApply`, and `UberPostProcess`.
    NoDShadowNoFogNoPost,
}

/// Optional per-frame live visual tuning overrides for `--live-tune` and runtime diagnostics.
/// Every `None` field leaves the scene's cooked/computed lighting untouched (**UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveRenderOverrides {
    pub sun_direction: Option<[f32; 3]>,
    pub sun_intensity_scale: Option<f32>,
    pub sun_color_rgb: Option<[f32; 3]>,
    pub shadow_strength: Option<f32>,
    pub shadow_bias: Option<f32>,
    pub fog_density_scale: Option<f32>,
    pub fog_color_rgb: Option<[f32; 3]>,
    pub sky_tint_rgb: Option<[f32; 3]>,
    pub aurora_intensity: Option<f32>,
    pub star_visibility: Option<f32>,
    pub cloud_brightness: Option<f32>,
}

/// Computes a texel-snapped orthographic directional shadow-map view-projection matrix (standard
/// `wgpu` NDC depth `[0, 1]` where `0` is closest to the sun and `1` is farthest) centered ahead of
/// the camera along `cam_forward` (**UNVERIFIED** host rendering math).
///
/// Returns `None` if `sun_toward` is non-finite, zero, or at/below the horizon (`z <= 0.02`).
fn compute_directional_shadow_vp(
    sun_toward: [f32; 3],
    eye: [f32; 3],
    cam_forward: [f64; 3],
    shadow_dim: u32,
) -> Option<Mat4> {
    if !sun_toward.iter().all(|v| v.is_finite())
        || !eye.iter().all(|v| v.is_finite())
        || !cam_forward.iter().all(|v| v.is_finite())
        || shadow_dim == 0
    {
        return None;
    }
    let sx = f64::from(sun_toward[0]);
    let sy = f64::from(sun_toward[1]);
    let sz = f64::from(sun_toward[2]);
    let s_len_sq = sx * sx + sy * sy + sz * sz;
    if !s_len_sq.is_finite() || s_len_sq <= 1e-10 {
        return None;
    }
    let inv_s = 1.0 / sqrt_f64(s_len_sq);
    let sun_u = [sx * inv_s, sy * inv_s, sz * inv_s];
    if sun_u[2] <= 0.02 {
        return None;
    }
    // Light rays travel along `-sun_u` (into shadow map +Z).
    let fwd = [-sun_u[0], -sun_u[1], -sun_u[2]];
    let up_ref = if fwd[2].abs() < 0.99 {
        [0.0_f64, 0.0, 1.0]
    } else {
        [1.0_f64, 0.0, 0.0]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot3 = |a: [f64; 3], b: [f64; 3]| -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] };
    let r_raw = cross(up_ref, fwd);
    let r_len = sqrt_f64(dot3(r_raw, r_raw));
    if !r_len.is_finite() || r_len <= 1e-10 {
        return None;
    }
    let right = [r_raw[0] / r_len, r_raw[1] / r_len, r_raw[2] / r_len];
    let up = cross(fwd, right);

    let fwd_off = f64::from(DIRECTIONAL_SHADOW_FORWARD_OFFSET_UU);
    let focus = [
        f64::from(eye[0]) + cam_forward[0] * fwd_off,
        f64::from(eye[1]) + cam_forward[1] * fwd_off,
        f64::from(eye[2]) + cam_forward[2] * fwd_off,
    ];
    let half_ext = f64::from(DIRECTIONAL_SHADOW_HALF_EXTENT_UU);
    let depth_half = f64::from(DIRECTIONAL_SHADOW_DEPTH_HALF_UU);
    let texel = (2.0 * half_ext) / f64::from(shadow_dim);

    let fx = (dot3(focus, right) / texel).floor() * texel;
    let fy = (dot3(focus, up) / texel).floor() * texel;
    let fz = dot3(focus, fwd);

    let inv_r = 1.0 / half_ext;
    let inv_2z = 1.0 / (2.0 * depth_half);
    let mat = Mat4 {
        cols: [
            [(right[0] * inv_r) as f32, (up[0] * inv_r) as f32, (fwd[0] * inv_2z) as f32, 0.0],
            [(right[1] * inv_r) as f32, (up[1] * inv_r) as f32, (fwd[1] * inv_2z) as f32, 0.0],
            [(right[2] * inv_r) as f32, (up[2] * inv_r) as f32, (fwd[2] * inv_2z) as f32, 0.0],
            [(-fx * inv_r) as f32, (-fy * inv_r) as f32, (-(fz - depth_half) * inv_2z) as f32, 1.0],
        ],
    };
    mat.is_finite().then_some(mat)
}

/// Inverts a column-major 4x4 matrix in `f64` via partial-pivoted Gauss-Jordan elimination.
/// Returns `None` if singular or non-finite.
fn invert_mat4_f64(m: &Mat4) -> Option<Mat4> {
    if !m.is_finite() {
        return None;
    }
    // Build augmented [A | I] in row-major order (m.cols[col][row]).
    let mut aug = [[0.0_f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            aug[r][c] = f64::from(m.cols[c][r]);
        }
        aug[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let mut pivot = col;
        let mut best = aug[col][col].abs();
        for r in (col + 1)..4 {
            let v = aug[r][col].abs();
            if v > best {
                best = v;
                pivot = r;
            }
        }
        if !best.is_finite() || best <= 1e-18 {
            return None;
        }
        if pivot != col {
            aug.swap(col, pivot);
        }
        let inv_diag = 1.0 / aug[col][col];
        for j in 0..8 {
            aug[col][j] *= inv_diag;
        }
        for r in 0..4 {
            if r == col {
                continue;
            }
            let f = aug[r][col];
            if f != 0.0 {
                for j in 0..8 {
                    aug[r][j] -= f * aug[col][j];
                }
            }
        }
    }
    let mut cols = [[0.0_f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            let v = aug[r][4 + c] as f32;
            if !v.is_finite() {
                return None;
            }
            cols[c][r] = v;
        }
    }
    Some(Mat4 { cols })
}

/// Packs the 32-byte `EdgeApplyUniforms` uniform buffer (`width, height, near_plane, mode`, `strength`).
fn edge_apply_uniform_bytes(
    width: u32,
    height: u32,
    near_plane: f32,
    is_foreground: bool,
    strength: f32,
) -> [u8; EDGE_APPLY_UNIFORM_BYTES as usize] {
    let floats: [f32; 8] = [
        width as f32,
        height as f32,
        if near_plane.is_finite() && near_plane > 0.0 { near_plane } else { crate::camera::NEAR },
        if is_foreground { 1.0 } else { 0.0 },
        if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 },
        0.0_f32, 0.0_f32, 0.0_f32,
    ];
    let mut out = [0u8; EDGE_APPLY_UNIFORM_BYTES as usize];
    for (i, v) in floats.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Packs the 208-byte `HeightFogUniforms` uniform buffer for fullscreen Pass 4.
/// When `lighting.fog.has_scene_fog` is set, packs the exact BL2 cooked `bEnabled = true`
/// fog slabs (`bl2_active_fog`, `bl2_active_fog2`); otherwise packs synthetic `FogParams` fields.
#[allow(clippy::too_many_arguments)]
fn height_fog_uniform_bytes(
    inv_view_proj: &Mat4,
    eye: [f32; 3],
    cam_fwd: [f32; 3],
    size: (u32, u32),
    near_plane: f32,
    lighting: &Lighting,
) -> Vec<u8> {
    let fog = lighting.fog.sanitized();
    let eye = if eye.iter().all(|c| c.is_finite()) { eye } else { [0.0; 3] };
    let fwd = if cam_fwd.iter().all(|c| c.is_finite()) { cam_fwd } else { [1.0, 0.0, 0.0] };
    let raw_ue3_exp = if fog.has_scene_fog { 1.0_f32 } else { 0.0_f32 };
    let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
        if fog.has_scene_fog {
            match fog.bl2_active_fog {
                Some(l1) => (
                    l1.color,
                    l1.start,
                    l1.start + 25_000.0,
                    l1.max_opacity,
                    l1.density,
                    l1.height,
                    l1.height_falloff,
                    l1.extinction_distance,
                    l1.is_slab,
                    fog.bl2_active_fog2,
                ),
                None => ([0.0; 3], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100_000_000.0, false, None),
            }
        } else {
            (
                fog.color,
                fog.start,
                fog.end,
                fog.max_opacity,
                fog.density,
                fog.height,
                fog.height_falloff,
                fog.extinction_distance,
                fog.is_slab,
                fog.secondary,
            )
        };
    let (f2_active, f2_col_max, f2_params, f2_extra) = match sec_layer {
        Some(l2) if l2.max_opacity > 0.0 => (
            1.0_f32,
            [l2.color[0], l2.color[1], l2.color[2], l2.max_opacity],
            [l2.density, l2.height, l2.height_falloff, l2.extinction_distance],
            [l2.start, if l2.is_slab { 1.0 } else { 0.0 }, near_plane, raw_ue3_exp],
        ),
        _ => (0.0, [0.0; 4], [0.0; 4], [0.0, 0.0, near_plane, raw_ue3_exp]),
    };
    let mut out = Vec::with_capacity(HEIGHT_FOG_UNIFORM_BYTES as usize);
    matrix_bytes(inv_view_proj, &mut out);
    let rows: [[f32; 4]; 9] = [
        [eye[0], eye[1], eye[2], p_start],
        [fwd[0], fwd[1], fwd[2], p_end],
        [p_col[0], p_col[1], p_col[2], p_max],
        [p_dens, p_height, p_falloff, p_ext],
        [if p_slab { 1.0 } else { 0.0 }, size.0 as f32, size.1 as f32, f2_active],
        f2_col_max,
        f2_params,
        f2_extra,
        [lighting.sun_direction[0], lighting.sun_direction[1], lighting.sun_direction[2], 0.0],
    ];
    for row in rows {
        for v in row {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    debug_assert_eq!(out.len(), HEIGHT_FOG_UNIFORM_BYTES as usize);
    out
}

/// Packs the 176-byte `LightAttenuationUniforms` buffer for the screen-space directional CSM
/// resolve pass (`LIGHT_ATTENUATION_SHADER`; **UNVERIFIED**).
fn light_attenuation_uniform_bytes(
    inv_view_proj: &Mat4,
    shadow_view_proj: &Mat4,
    eye: [f32; 3],
    sun_dir: [f32; 3],
    size: (u32, u32),
    shadow_params: [f32; 4],
) -> Vec<u8> {
    let safe_mat = |m: &Mat4| {
        if m.cols.iter().flatten().all(|v| v.is_finite()) { *m } else { Mat4::IDENTITY }
    };
    let eye = if eye.iter().all(|c| c.is_finite()) { eye } else { [0.0; 3] };
    let sun = if sun_dir.iter().all(|c| c.is_finite()) { sun_dir } else { [0.0, 0.0, 1.0] };
    let sp = shadow_params.map(|v| if v.is_finite() { v } else { 0.0 });
    let mut out = Vec::with_capacity(LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
    matrix_bytes(&safe_mat(inv_view_proj), &mut out);
    matrix_bytes(&safe_mat(shadow_view_proj), &mut out);
    let rows: [[f32; 4]; 3] = [
        [eye[0], eye[1], eye[2], size.0 as f32],
        [sun[0], sun[1], sun[2], size.1 as f32],
        sp,
    ];
    for row in rows {
        for v in row {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    debug_assert_eq!(out.len(), LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
    out
}

/// The per-frame uniforms for `view_proj`, `eye`, and `lighting` (including distance fog, optional rim colour,
/// optional dynamic sky `Time_of_Day` override, directional shadow parameters, and celestial sky inputs).
#[cfg(test)]
fn globals_bytes(view_proj: &Mat4, eye: [f32; 3], lighting: &Lighting) -> Vec<u8> {
    globals_bytes_with_sky_time(view_proj, eye, lighting, lighting.sky_time_of_day())
}

#[cfg(test)]
fn globals_bytes_with_sky_time(
    view_proj: &Mat4,
    eye: [f32; 3],
    lighting: &Lighting,
    sky_time_of_day: Option<f32>,
) -> Vec<u8> {
    let default_fwd = [1.0, 0.0, 0.0];
    globals_bytes_full(
        view_proj,
        eye,
        default_fwd,
        lighting,
        sky_time_of_day,
        &Mat4::IDENTITY,
        [0.0, DEFAULT_DIRECTIONAL_SHADOW_BIAS, 1.0 / (DIRECTIONAL_SHADOW_MAP_SIZE as f32), 0.0],
        None,
        false,
        true,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn globals_bytes_full(
    view_proj: &Mat4,
    eye: [f32; 3],
    cam_fwd: [f32; 3],
    lighting: &Lighting,
    sky_time_of_day: Option<f32>,
    shadow_view_proj: &Mat4,
    shadow_params: [f32; 4],
    sky_tint_rgb: Option<[f32; 3]>,
    opaque_inline_fog: bool,
    blended_fog_enabled: bool,
    has_borealis_mesh: bool,
) -> Vec<u8> {
    let fog = lighting.fog.sanitized();
    let eye = if eye.iter().all(|c| c.is_finite()) { eye } else { [0.0; 3] };
    let fwd = if cam_fwd.iter().all(|c| c.is_finite()) { cam_fwd } else { [1.0, 0.0, 0.0] };
    let rim_row = match lighting.rim_color().and_then(sanitize_rim_color) {
        Some(c) => [c[0], c[1], c[2], DEFAULT_RIM_COLOR_BLEND],
        None => [0.0; 4],
    };
    let (sky_col, sky_override) = match sky_time_of_day.and_then(normalize_sky_time_column) {
        Some(col) => (col, 1.0),
        None => (0.0, 0.0),
    };
    let raw_ue3_exp = if fog.has_scene_fog { 1.0_f32 } else { 0.0_f32 };
    let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
        if fog.has_scene_fog {
            match fog.bl2_active_fog {
                Some(l1) => (
                    l1.color,
                    l1.start,
                    l1.start + 25_000.0,
                    l1.max_opacity,
                    l1.density,
                    l1.height,
                    l1.height_falloff,
                    l1.extinction_distance,
                    l1.is_slab,
                    fog.bl2_active_fog2,
                ),
                None => ([0.0; 3], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100_000_000.0, false, None),
            }
        } else {
            (
                fog.color,
                fog.start,
                fog.end,
                fog.max_opacity,
                fog.density,
                fog.height,
                fog.height_falloff,
                fog.extinction_distance,
                fog.is_slab,
                fog.secondary,
            )
        };
    let (fog2_color_max, fog2_params, fog2_extra) = match sec_layer {
        Some(l2) => (
            [l2.color[0], l2.color[1], l2.color[2], l2.max_opacity],
            [l2.start, l2.density, l2.height, l2.height_falloff],
            [
                if l2.is_slab { 1.0 } else { 0.0 },
                l2.extinction_distance,
                sky_col,
                sky_override,
            ],
        ),
        None => ([0.0; 4], [0.0; 4], [0.0, 0.0, sky_col, sky_override]),
    };
    let lightmap_tint_row = match fog.lightmap_tint {
        Some(t) if t.iter().all(|c| c.is_finite() && *c >= 0.0) => [
            t[0].clamp(0.0, 64.0),
            t[1].clamp(0.0, 64.0),
            t[2].clamp(0.0, 64.0),
            fog.sky_twilight_weight.clamp(0.0, 1.0),
        ],
        _ => [1.0, 1.0, 1.0, 0.0],
    };
    let s_tod = match fog.tod_specular_tint {
        Some(t) if t.iter().all(|c| c.is_finite() && *c >= 0.0) => [
            t[0].clamp(0.0, 64.0),
            t[1].clamp(0.0, 64.0),
            t[2].clamp(0.0, 64.0),
        ],
        _ => [lightmap_tint_row[0], lightmap_tint_row[1], lightmap_tint_row[2]],
    };
    let sdf = fog.sdf_shadow_params;
    let celestial_a = [
        fog.aurora_intensity.clamp(0.0, 2.0),
        fog.aurora_ribbon_phase.rem_euclid(1.0),
        fog.star_visibility.clamp(0.0, 2.0),
        fog.star_twinkle_phase.rem_euclid(1.0),
    ];
    let celestial_b = [
        fog.cloud_brightness.clamp(0.0, 4.0),
        fog.sunlit_horizon_glow.clamp(0.0, 2.0),
        if fog.sky_time_sec.is_finite() { fog.sky_time_sec } else { 0.0 },
        SKY_HORIZON_TRACK_COLOR_MULT,
    ];
    let sky_tint_row = match sky_tint_rgb.filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)) {
        Some(c) => [c[0].clamp(0.0, 4.0), c[1].clamp(0.0, 4.0), c[2].clamp(0.0, 4.0), 1.0],
        None => [1.0, 1.0, 1.0, 0.0],
    };
    let tod_spec_sdf = [s_tod[0], s_tod[1], s_tod[2], sdf[2].clamp(0.25, 16.0)];
    let sdf_sky_ctrl = [
        sdf[0],
        sdf[1].clamp(1.0, 100.0),
        if opaque_inline_fog { 1.0 } else { 0.0 },
        if blended_fog_enabled { 1.0 } else { 0.0 },
    ];
    let sky_mat_params = [
        fog.sky_brightness_override.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0),
        fog.sky_cloud_brightness_override.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(-1.0),
        if fog.sky_sun_spot_brightness.is_finite() && fog.sky_sun_spot_brightness > 0.0 {
            fog.sky_sun_spot_brightness
        } else {
            2.0
        },
        fog.sky_cloud_cap_opacity_override.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0),
    ];
    let cam_fwd_ctrl = [fwd[0], fwd[1], fwd[2], if has_borealis_mesh { 1.0 } else { 0.0 }];
    let (raw_u, raw_l) = fog.raw_sky.unwrap_or((lighting.sky_upper, lighting.sky_lower));
    let raw_sky_upper_row = [raw_u[0], raw_u[1], raw_u[2], raw_ue3_exp];
    let raw_sky_lower_row = [raw_l[0], raw_l[1], raw_l[2], 0.0];
    let mut out = Vec::with_capacity(GLOBALS_BYTES as usize);
    matrix_bytes(view_proj, &mut out);
    let rows: [[f32; 4]; 12] = [
        [lighting.sun_direction[0], lighting.sun_direction[1], lighting.sun_direction[2], p_start],
        [lighting.sun[0], lighting.sun[1], lighting.sun[2], p_end],
        [lighting.sky_upper[0], lighting.sky_upper[1], lighting.sky_upper[2], p_max],
        [lighting.sky_lower[0], lighting.sky_lower[1], lighting.sky_lower[2], p_height],
        [lighting.exposure, p_dens, p_falloff, fog.inscatter_strength],
        [eye[0], eye[1], eye[2], if p_slab { 1.0 } else { 0.0 }],
        [p_col[0], p_col[1], p_col[2], p_ext],
        rim_row,
        fog2_color_max,
        fog2_params,
        fog2_extra,
        lightmap_tint_row,
    ];
    for row in rows {
        for v in row {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    matrix_bytes(shadow_view_proj, &mut out);
    let tail_rows: [[f32; 4]; 10] = [
        shadow_params,
        celestial_a,
        celestial_b,
        sky_tint_row,
        tod_spec_sdf,
        sdf_sky_ctrl,
        sky_mat_params,
        cam_fwd_ctrl,
        raw_sky_upper_row,
        raw_sky_lower_row,
    ];
    for row in tail_rows {
        for v in row {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    debug_assert_eq!(out.len(), GLOBALS_BYTES as usize);
    out
}

/// Packs an ordered iterator of valid dynamic lights (up to `max_lights.min(MAX_DYNAMIC_LIGHTS)`)
/// directly into `out` (resized/cleared to `LIGHTS_BUFFER_BYTES`), returning the active light count packed.
/// Reuses `out`'s allocation so per-frame GPU light uploads allocate zero heap memory.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
fn pack_dynamic_lights_ordered_into<'a>(
    lights: impl IntoIterator<Item = &'a DynamicLight>,
    max_lights: usize,
    out: &mut Vec<u8>,
) -> usize {
    let cap = max_lights.min(MAX_DYNAMIC_LIGHTS);
    let total_bytes = LIGHTS_BUFFER_BYTES as usize;
    if out.len() != total_bytes {
        out.resize(total_bytes, 0u8);
    } else {
        out.fill(0u8);
    }
    let mut active = 0usize;
    let mut offset = 16usize;
    for light in lights {
        if active >= cap {
            break;
        }
        if !light.is_valid() {
            continue;
        }
        let inv_radius = 1.0 / light.radius;
        let scaled_color = [
            light.color[0] * light.brightness,
            light.color[1] * light.brightness,
            light.color[2] * light.brightness,
        ];
        if !inv_radius.is_finite() || !scaled_color.iter().all(|c| c.is_finite()) {
            continue;
        }
        let (kind_f, dir, cos_outer, cos_inner) = if light.kind == DynamicLightKind::Spot {
            let len_sq = f64::from(light.direction[0]) * f64::from(light.direction[0])
                + f64::from(light.direction[1]) * f64::from(light.direction[1])
                + f64::from(light.direction[2]) * f64::from(light.direction[2]);
            if !len_sq.is_finite() || len_sq <= 1e-10 {
                continue;
            }
            let inv_len = 1.0 / sqrt_f64(len_sq);
            let unit_dir = [
                (f64::from(light.direction[0]) * inv_len) as f32,
                (f64::from(light.direction[1]) * inv_len) as f32,
                (f64::from(light.direction[2]) * inv_len) as f32,
            ];
            let outer_rad = f64::from(light.outer_cone_deg) * (std::f64::consts::PI / 180.0);
            let inner_rad = f64::from(light.inner_cone_deg) * (std::f64::consts::PI / 180.0);
            let c_outer = cos_f64(outer_rad) as f32;
            let c_inner = cos_f64(inner_rad) as f32;
            if !unit_dir.iter().all(|c| c.is_finite()) || !c_outer.is_finite() || !c_inner.is_finite() {
                continue;
            }
            (1.0f32, unit_dir, c_outer, c_inner)
        } else {
            (0.0f32, [0.0, 0.0, -1.0], -1.0, 1.0)
        };
        let falloff = light.sanitized_falloff_exponent();
        let static_baked_f = if light.is_static_baked { 1.0f32 } else { 0.0f32 };
        let floats: [f32; 16] = [
            light.position[0], light.position[1], light.position[2], inv_radius,
            scaled_color[0], scaled_color[1], scaled_color[2], kind_f,
            dir[0], dir[1], dir[2], cos_outer,
            cos_inner, falloff, static_baked_f, 0.0,
        ];
        for v in floats {
            out[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
            offset += 4;
        }
        active += 1;
    }
    let count_u32 = u32::try_from(active).unwrap_or(0);
    out[0..4].copy_from_slice(&count_u32.to_le_bytes());
    active
}

/// Packs up to `max_lights.min(MAX_DYNAMIC_LIGHTS)` finite point/spot lights deterministically into
/// the GPU `LightBuffer` layout (`LIGHTS_BUFFER_BYTES` bytes). Returns `(buffer_bytes, active_count)`.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
pub fn pack_dynamic_lights_capped(lights: &[DynamicLight], max_lights: usize) -> (Vec<u8>, usize) {
    let cap = max_lights.min(MAX_DYNAMIC_LIGHTS);
    let selected = select_dynamic_lights(lights, cap);
    let mut out = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    let active = pack_dynamic_lights_ordered_into(&selected, cap, &mut out);
    (out, active)
}

/// Packs up to [`MAX_DYNAMIC_LIGHTS`] finite point/spot lights deterministically into the GPU `LightBuffer` layout
/// (`LIGHTS_BUFFER_BYTES` bytes). Returns `(buffer_bytes, active_count)`.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
pub fn pack_dynamic_lights(lights: &[DynamicLight]) -> (Vec<u8>, usize) {
    pack_dynamic_lights_capped(lights, MAX_DYNAMIC_LIGHTS)
}

/// The mips of `texture` the GPU can take as one chain: the first resident mip and each following one that halves
/// it (to at least 1), as long as the sizes fit `max_dimension`.
fn mip_chain(texture: &TextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        match expect {
            None if size.0 <= max_dimension && size.1 <= max_dimension => {}
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        chain.push(i);
        if size == (1, 1) {
            break;
        }
        expect = Some(((size.0 / 2).max(1), (size.1 / 2).max(1)));
    }
    chain
}

/// The mips of a block-compressed texture the GPU can upload directly as BC1/BC3: starts at the first resident
/// mip that fits `max_dimension` and is 4x4 block-aligned (`width >= 4`, `height >= 4`, both multiples of 4),
/// and keeps every following mip that halves the previous dimensions (to at least 1) and matches the exact BC
/// block byte count. Returns empty when the largest fitting mip is not 4x4-aligned (falling back to RGBA8).
fn bc_mip_chain(texture: &CompressedTextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        match expect {
            None if size.0 <= max_dimension && size.1 <= max_dimension => {
                if size.0 < 4 || size.1 < 4 || size.0 % 4 != 0 || size.1 % 4 != 0 {
                    return Vec::new();
                }
            }
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        if texture.format.expected_bytes(size.0, size.1) != Ok(mip.data.len()) {
            if chain.is_empty() {
                return Vec::new();
            }
            break;
        }
        chain.push(i);
        if size == (1, 1) {
            break;
        }
        expect = Some(((size.0 / 2).max(1), (size.1 / 2).max(1)));
    }
    chain
}

/// Where the renderer gets a decoded texture by object path.
pub type TextureSource = Box<dyn FnMut(&str) -> Result<TextureAsset, String>>;
/// Where the renderer gets a GPU-ready texture (native BC1/BC3 blocks or RGBA8) by object path.
pub type GpuTextureSource = Box<dyn FnMut(&str) -> Result<GpuTexture, String>>;

/// What the upload counted.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UploadStats {
    pub meshes: usize,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub instance_bytes: u64,
    /// Textures decoded and uploaded (a texture uploaded both as colour and as data counts twice).
    pub textures: usize,
    /// Candidate textures that did not decode, or had no mip the device takes (each skipped for the next).
    pub textures_failed: usize,
    pub texture_bytes: u64,
    /// Materials drawn with a later candidate because a better one failed.
    pub fallbacks: usize,
    /// Materials with candidates of which none decoded, drawn grey.
    pub grey_materials: usize,
    /// Material slots uploaded.
    pub slots: usize,
    /// Material slots with a decoded tangent-space normal map bound (lane V4).
    pub normal_maps: usize,
    /// Material slots with a decoded emissive texture bound (lane V4).
    pub emissive_maps: usize,
    /// Material slots with a decoded linear specular map bound (lane VP2).
    pub specular_maps: usize,
    /// Sky batches drawn with both their textures (the strip and the clouds); a sky batch missing one is drawn
    /// with grey in its place and not counted.
    pub sky_batches: usize,
    /// Translucent slots not drawn because their diffuse has no alpha below 255 (a DXT1 texture, say): the opacity
    /// comes from the stripped graph, and drawing the diffuse's alpha would draw the whole surface opaque.
    pub translucent_without_alpha: usize,
    /// Blended slots (translucent, additive, modulate) with diffuse candidates of which none decoded, not drawn:
    /// grey in their place would cover, veil or darken what is behind (they are in `grey_materials` too).
    pub blended_undecoded: usize,
    /// Section instances of the slots of `translucent_without_alpha` and `blended_undecoded`, not drawn.
    pub skipped_instances: usize,
    /// Lighting slots uploaded (lane H9), and those whose light map or shadow map textures did not all decode (their
    /// instances are drawn without the part that failed).
    pub lightings: usize,
    pub lighting_failed: usize,
    /// Bytes of per-vertex light map samples uploaded.
    pub vertex_light_bytes: u64,
}

/// Optional secondary height-fog layer parameters for UE3 multi-layer height fog (e.g. `Glacial_P`
/// Kismet-activated foreground mist + `Glacial_Light` far/high atmospheric haze; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogLayerParams {
    pub color: [f32; 3],
    pub start: f32,
    pub max_opacity: f32,
    pub height: f32,
    pub height_falloff: f32,
    pub density: f32,
    pub extinction_distance: f32,
    pub is_slab: bool,
}

impl FogLayerParams {
    pub fn sanitized(self) -> Self {
        let color = sanitize_rgb(self.color, [0.45, 0.58, 0.74]);
        let start = if self.start.is_finite() {
            self.start.max(0.0)
        } else {
            0.0
        };
        let max_opacity = if self.max_opacity.is_finite() {
            self.max_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let height = if self.height.is_finite() {
            self.height
        } else {
            DEFAULT_FOG_HEIGHT
        };
        let height_falloff = if self.height_falloff.is_finite() {
            self.height_falloff.clamp(0.0, 0.05)
        } else {
            0.0
        };
        let density = if self.density.is_finite() {
            self.density.clamp(0.0, 0.05)
        } else {
            0.0
        };
        let extinction_distance = if self.extinction_distance.is_finite() {
            self.extinction_distance.max(start)
        } else {
            100_000.0_f32.max(start)
        };
        Self {
            color,
            start,
            max_opacity,
            height,
            height_falloff,
            density,
            extinction_distance,
            is_slab: self.is_slab,
        }
    }
}

/// Clean-room multi-layer UE3 Height Fog (`HeightFogComponent` uniform-below-ceiling slab +
/// `ExponentialHeightFogComponent` + legacy linear fog) parameters shared across static meshes, terrain,
/// BSP, and sky-dome horizon blending (**UNVERIFIED** host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogParams {
    /// Linear RGB fog colour (sky horizon tint).
    pub color: [f32; 3],
    /// Distance in UE3 uu where fog begins (`StartDistance`).
    pub start: f32,
    /// Distance in UE3 uu where legacy linear fog (`density == 0.0`) reaches `max_opacity`.
    pub end: f32,
    /// Maximum fog blend factor in `0.0..=1.0` (`0.0` disables fog).
    pub max_opacity: f32,
    /// Reference fog plane height in world Z UE3 uu (`HeightFogComponent.Height` or Sanctuary horizon fallback).
    pub height: f32,
    /// Exponential vertical falloff rate in `1/uu` above `height`.
    pub height_falloff: f32,
    /// Fog density in `1/uu` (`> 0.0` selects UE3 height fog; `0.0` uses linear `start..end`).
    pub density: f32,
    /// Warm directional sun inscattering blend weight in `0.0..=1.0`.
    pub inscatter_strength: f32,
    /// `true` for classic UE3 `HeightFogComponent` uniform-below-ceiling slab evaluation with soft ~900 uu
    /// taper above `height`; `false` for `ExponentialHeightFogComponent`.
    pub is_slab: bool,
    /// Maximum world distance (uu) over which height fog integrates (`HeightFogComponent.ExtinctionDistance`).
    pub extinction_distance: f32,
    /// Optional secondary stacked height-fog layer (`None` on single-layer maps such as `Sanctuary_P`).
    pub secondary: Option<FogLayerParams>,
    /// Optional cooked `PostProcessSettings.RimShader_Color` carried alongside scene lighting
    /// (stored here for backwards-compatibility with existing `Lighting` struct literals; **UNVERIFIED**).
    pub(crate) rim_color: Option<[f32; 3]>,
    /// Optional dynamic Day/Night chromaticity tint applied to baked static-mesh lightmaps so static
    /// meshes (e.g. `Glacial_P` snow drifts) match dynamic terrain lighting under twilight Matinee
    /// lighting (`None` => `[1, 1, 1]` on static daytime maps like `Sanctuary_P`; **UNVERIFIED**).
    pub(crate) lightmap_tint: Option<[f32; 3]>,
    /// Optional twilight sky dome chromaticity harmonization weight in `0.0..=1.0` (`0.0` on static
    /// maps like `Sanctuary_P`; **UNVERIFIED**).
    pub(crate) sky_twilight_weight: f32,
    /// Optional dynamic sky `Time_of_Day` override (`0.0..SKY_TIME_AXIS`) driving the sky strip column
    /// (`material.sky.x` / `globals.fog2_extra.z`; `None` keeps the cooked sky scalar; **UNVERIFIED**).
    pub(crate) sky_time_of_day: Option<f32>,
    /// Procedural Glacial aurora borealis intensity (`0.0` disables; **UNVERIFIED**).
    pub(crate) aurora_intensity: f32,
    /// Procedural Glacial aurora borealis curtain phase in `[0.0, 1.0)` (**UNVERIFIED**).
    pub(crate) aurora_ribbon_phase: f32,
    /// Procedural upper-sky pinpoint starfield visibility (`0.0` disables; **UNVERIFIED**).
    pub(crate) star_visibility: f32,
    /// Procedural starfield twinkle phase in `[0.0, 1.0)` (**UNVERIFIED**).
    pub(crate) star_twinkle_phase: f32,
    /// Sunlit sky cloud brightness multiplier (`1.0` default; **UNVERIFIED**).
    pub(crate) cloud_brightness: f32,
    /// Daytime sunlit horizon/cloud scatter glow weight (`0.0` disables extra Mie glare; **UNVERIFIED**).
    pub(crate) sunlit_horizon_glow: f32,
    /// Exact BL2 dominant lightmap specular tint `S_tod` (`GBXDominantLightmapSpecularColor`).
    pub(crate) tod_specular_tint: Option<[f32; 3]>,
    /// Exact BL2 `ShadowMap2D` SDF decode parameters `(P_x, P_y, P_z)` from `LightmassSettings`.
    pub(crate) sdf_shadow_params: [f32; 3],
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `sky_brightness` override.
    pub(crate) sky_brightness_override: Option<f32>,
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `p_CouldBrightness` override.
    pub(crate) sky_cloud_brightness_override: Option<f32>,
    /// Matinee `Mat_SkyTimeOfDay_Master` `Sun_spot_brightness` (default `2.0`).
    pub(crate) sky_sun_spot_brightness: f32,
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `cloud_cap_opacity` override.
    pub(crate) sky_cloud_cap_opacity_override: Option<f32>,
    /// Optional Matinee `Master_ArauraBorealis` `p_EnableAurara` override.
    pub(crate) enable_aurora_override: Option<f32>,
    /// Optional Matinee `Horizion_track_color_multiplier` RGB override.
    pub(crate) sky_horizon_color_multiplier_override: Option<[f32; 3]>,
    /// Elapsed sky animation time in seconds (for `Mat_SkyTimeOfDay_Master` & `Master_ArauraBorealis`).
    pub(crate) sky_time_sec: f32,
    /// Exact BL2 active (`bEnabled = true`, `!kismet_activated`) primary & secondary height-fog slabs
    /// with raw cooked parameters (`basepass_fog_sky_spec.md` §4.1-4.2; zero density/start/color distortion).
    pub(crate) bl2_active_fog: Option<FogLayerParams>,
    pub(crate) bl2_active_fog2: Option<FogLayerParams>,
    /// `true` when constructed from a `SceneLights` that carried cooked fog components (so GPU shaders
    /// use `bl2_active_fog` / `bl2_active_fog2` strictly rather than legacy calibrated public fields).
    pub(crate) has_scene_fog: bool,
    /// Raw unboosted cooked `SkyLight` `(upper, lower)` for exact BL2 quadratic lightmapped BasePass
    /// (`basepass_fog_sky_spec.md` §1.4), while `Lighting.sky_upper/sky_lower` keep legacy GI fields.
    pub(crate) raw_sky: Option<([f32; 3], [f32; 3])>,
}

/// Evaluates exact BL2 classic `HeightFogComponent` transmittance `T` for one horizontal slab `[h_min, h_max]`:
/// - Sharp ceiling at `h_max` (zero taper above `h_max`)
/// - `ExtinctionDistance` forces `T = 0.0` (100% opaque fog) when `path >= extinction_distance`
/// - Otherwise `T = (1.0 - density)^path` (`basepass_fog_sky_spec.md` §4.1).
#[allow(clippy::too_many_arguments)]
fn eval_classic_slab_transmittance_cpu(
    eye_z: f32,
    frag_z: f32,
    z_view: f32,
    h_min: f32,
    h_max: f32,
    start: f32,
    density: f32,
    extinction_distance: f32,
) -> f32 {
    if !eye_z.is_finite()
        || !frag_z.is_finite()
        || !z_view.is_finite()
        || z_view <= start
        || density <= 0.0
        || h_max <= h_min
    {
        return 1.0;
    }
    let dz = f64::from(frag_z) - f64::from(eye_z);
    let inv_dz = if dz.abs() < 0.001 { 1000.0 } else { 1.0 / dz };
    let t_min = ((f64::from(h_min) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let t_max = ((f64::from(h_max) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let path = (t_max - t_min).abs() * (f64::from(z_view) - f64::from(start)).max(0.0);
    if path <= 0.0 {
        return 1.0;
    }
    if extinction_distance.is_finite()
        && extinction_distance > 0.0
        && path >= f64::from(extinction_distance)
    {
        return 0.0;
    }
    let base = (1.0 - f64::from(density).min(0.999_999)).max(1e-6);
    let log_t = (path * ow_core::num::ln_f64(base)).max(-60.0);
    let t = ow_core::num::exp_f64(log_t);
    if t.is_finite() { (t as f32).clamp(0.0, 1.0) } else { 0.0 }
}

/// Evaluates one legacy height-fog layer's opacity factor `0..=max_opacity` on CPU (preserved for
/// backwards compatibility with [`FogParams::eval_height_fog_factor`]; exact BL2 rendering uses
/// [`FogParams::eval_height_fog_transmittance_and_inscatter`]).
#[allow(clippy::too_many_arguments)]
fn eval_legacy_fog_layer_cpu(
    eye_z: f32,
    frag_z: f32,
    dist: f32,
    start: f32,
    end: f32,
    max_opacity: f32,
    height: f32,
    height_falloff: f32,
    density: f32,
    is_slab: bool,
    extinction_distance: f32,
) -> f32 {
    if !eye_z.is_finite() || !frag_z.is_finite() || !dist.is_finite() || dist <= 0.0 || max_opacity <= 0.0 {
        return 0.0;
    }
    if density <= 0.0 {
        if end <= start || dist <= start {
            return 0.0;
        }
        return (((dist - start) / (end - start)).clamp(0.0, 1.0) * max_opacity).clamp(0.0, max_opacity);
    }
    if dist <= start {
        return 0.0;
    }
    let d_eff = (dist.min(extinction_distance.max(start)) - start).max(0.0);
    if d_eff <= 0.0 {
        return 0.0;
    }
    if is_slab {
        let ceiling = f64::from(height);
        let z0 = f64::from(eye_z);
        let z1 = f64::from(frag_z);
        let dz = z1 - z0;
        let slab_frac = if z0 <= ceiling && z1 <= ceiling {
            1.0_f64
        } else if z0 > ceiling && z1 > ceiling {
            let above = (z0.min(z1) - ceiling).max(0.0);
            ow_core::num::exp_f64(-(above / 900.0).min(20.0))
        } else if dz.abs() < 1e-4 {
            if z0 <= ceiling { 1.0 } else { 0.0 }
        } else {
            let t_cross = ((ceiling - z0) / dz).clamp(0.0, 1.0);
            if z0 <= ceiling { t_cross } else { 1.0 - t_cross }
        };
        let optical = (f64::from(density) * f64::from(d_eff) * slab_frac).clamp(0.0, 40.0);
        let raw = (1.0 - ow_core::num::exp_f64(-optical)) as f32;
        return raw.clamp(0.0, max_opacity);
    }
    let hf = f64::from(height_falloff.max(0.0));
    let d_cam = f64::from(density) * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0));
    let x = (hf * (f64::from(frag_z) - f64::from(eye_z))).clamp(-20.0, 20.0);
    let i_line = if x.abs() < 1e-4 { 1.0 } else { (1.0 - ow_core::num::exp_f64(-x)) / x };
    let optical = (d_cam * f64::from(d_eff) * i_line).clamp(0.0, 40.0);
    let raw = (1.0 - ow_core::num::exp_f64(-optical)) as f32;
    raw.clamp(0.0, max_opacity)
}

/// Evaluates one exact BL2 height-fog layer's transmittance `T` on CPU (`basepass_fog_sky_spec.md` §4.1-4.2).
#[allow(clippy::too_many_arguments)]
fn eval_exact_fog_layer_t_cpu(
    eye_z: f32,
    frag_z: f32,
    dist: f32,
    start: f32,
    end: f32,
    max_opacity: f32,
    height: f32,
    height_falloff: f32,
    density: f32,
    is_slab: bool,
    extinction_distance: f32,
    raw_ue3_units: bool,
) -> f32 {
    if !eye_z.is_finite() || !frag_z.is_finite() || !dist.is_finite() || dist <= 0.0 || max_opacity <= 0.0 {
        return 1.0;
    }
    if density <= 0.0 {
        if end <= start || dist <= start {
            return 1.0;
        }
        let f = (((dist - start) / (end - start)).clamp(0.0, 1.0) * max_opacity).clamp(0.0, max_opacity);
        return (1.0 - f).clamp(0.0, 1.0);
    }
    if is_slab {
        return eval_classic_slab_transmittance_cpu(
            eye_z,
            frag_z,
            dist,
            -262_144.0,
            height,
            start,
            density,
            extinction_distance,
        );
    }
    if dist <= start {
        return 1.0;
    }
    if raw_ue3_units {
        let d0 = f64::from(density) * 0.001;
        let hf = f64::from(height_falloff.max(0.0)) * 0.001;
        let ln2 = std::f64::consts::LN_2;
        let d_cam = d0 * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0) * ln2);
        let dz = f64::from(frag_z) - f64::from(eye_z);
        let vz_safe = if dz.abs() < 0.01 { 0.01 } else { dz };
        let x = (vz_safe * hf).clamp(-20.0, 20.0);
        let i_line = if x.abs() < 1e-4 {
            ln2
        } else {
            (1.0 - ow_core::num::exp_f64(-x * ln2)) / x
        };
        let tau = (f64::from(dist) - f64::from(start)).max(0.0) * d_cam * i_line;
        let t = ow_core::num::exp_f64(-tau.max(0.0).min(40.0) * ln2).clamp(0.0, 1.0);
        return (t.max(1.0 - f64::from(max_opacity.clamp(0.0, 1.0))) as f32).clamp(0.0, 1.0);
    }
    let hf = f64::from(height_falloff.max(0.0));
    let d_cam = f64::from(density) * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0));
    let x = (hf * (f64::from(frag_z) - f64::from(eye_z))).clamp(-20.0, 20.0);
    let i_line = if x.abs() < 1e-4 { 1.0 } else { (1.0 - ow_core::num::exp_f64(-x)) / x };
    let tau = (f64::from(dist) - f64::from(start)).max(0.0) * d_cam * i_line;
    let t = ow_core::num::exp_f64(-tau.max(0.0).min(40.0)).clamp(0.0, 1.0);
    (t.max(1.0 - f64::from(max_opacity.clamp(0.0, 1.0))) as f32).clamp(0.0, 1.0)
}

/// Stack-only numeric parameters of one decoded `HeightFog` layer, allowing zero-allocation
/// per-frame Day/Night fog calibration in [`calibrate_height_fog_layer_values`].
#[derive(Debug, Clone, Copy)]
struct HeightFogValues {
    height: f32,
    color: [f32; 3],
    brightness: f32,
    density: f32,
    start_distance: f32,
    extinction_distance: f32,
    is_exponential: bool,
    height_falloff: Option<f32>,
    max_opacity: Option<f32>,
}

impl HeightFogValues {
    fn from_height_fog(hf: &crate::lighting::HeightFog) -> Self {
        Self {
            height: hf.height,
            color: hf.color,
            brightness: hf.brightness,
            density: hf.density,
            start_distance: hf.start_distance,
            extinction_distance: hf.extinction_distance,
            is_exponential: hf.is_exponential,
            height_falloff: hf.height_falloff,
            max_opacity: hf.max_opacity,
        }
    }

    fn with_daynight_sample(mut self, sample: &crate::daynight::DayNightSample) -> Self {
        if let Some(rgb) = sample.fog_color
            && rgb.iter().all(|c| c.is_finite())
        {
            self.color = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
        }
        if let Some(d) = sample.fog_density.filter(|v| v.is_finite() && *v > 0.0) {
            self.density = d;
        }
        if let Some(b) = sample.fog_brightness.filter(|v| v.is_finite() && *v >= 0.0) {
            self.brightness = b;
        }
        if let Some(start) = sample.fog_start.filter(|v| v.is_finite() && *v >= 0.0) {
            self.start_distance = start;
            if self.extinction_distance.is_finite() {
                self.extinction_distance = self.extinction_distance.max(start);
            }
        }
        if let Some(h) = sample.fog_height.filter(|v| v.is_finite()) {
            self.height = h;
        }
        self
    }
}

/// Converts one decoded `HeightFog` (`HeightFogComponent` or `ExponentialHeightFogComponent`) into
/// exact raw BL2 [`FogLayerParams`] (`basepass_fog_sky_spec.md` §4.1-4.2; zero density/start/color distortion).
fn exact_height_fog_layer_values(hf: HeightFogValues) -> FogLayerParams {
    let height = if hf.height.is_finite() {
        hf.height
    } else {
        DEFAULT_FOG_HEIGHT
    };
    let density = if hf.density.is_finite() && hf.density > 0.0 { hf.density } else { 0.0 };
    let brightness = if hf.brightness.is_finite() && hf.brightness >= 0.0 { hf.brightness } else { 1.0 };
    let color = [0, 1, 2].map(|k| {
        let c = if hf.color[k].is_finite() && hf.color[k] >= 0.0 { hf.color[k] } else { 0.0 };
        (c * brightness).clamp(0.0, 16.0)
    });
    let start = if hf.start_distance.is_finite() && hf.start_distance >= 0.0 { hf.start_distance } else { 0.0 };
    let extinction_distance = if hf.extinction_distance.is_finite() && hf.extinction_distance > 0.0 {
        hf.extinction_distance
    } else {
        100_000_000.0
    };

    if hf.is_exponential {
        let height_falloff = hf
            .height_falloff
            .filter(|f| f.is_finite() && *f >= 0.0)
            .unwrap_or(0.02);
        let max_opacity = hf
            .max_opacity
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        return FogLayerParams {
            color,
            start,
            max_opacity,
            height,
            height_falloff,
            density,
            extinction_distance: extinction_distance.max(start),
            is_slab: false,
        };
    }

    // Exact classic HeightFogComponent: no FogMaxOpacity cap (`1.0`), raw density, raw StartDistance,
    // exact sharp ceiling at `height`, exact `ExtinctionDistance` (`T = 0` when `path >= extinction`).
    FogLayerParams {
        color,
        start,
        max_opacity: 1.0,
        height,
        height_falloff: 0.0,
        density,
        extinction_distance,
        is_slab: true,
    }
}

/// Legacy calibrated [`FogLayerParams`] builder for backwards-compatible public [`FogParams`] fields
/// (exact BL2 GPU rendering uses [`exact_height_fog_layer_values`] via `bl2_active_fog`).
fn calibrate_height_fog_layer_values(hf: HeightFogValues, is_secondary: bool) -> FogLayerParams {
    let height = if hf.height.is_finite() {
        hf.height
    } else {
        DEFAULT_FOG_HEIGHT
    };
    let raw_density = if hf.density.is_finite() && hf.density > 0.0 {
        hf.density
    } else {
        1e-6
    };
    let raw_scale = if hf.brightness.is_finite() {
        hf.brightness.clamp(0.30, 2.2)
    } else {
        1.0
    };
    let shoulder = (raw_scale - 1.0).max(0.0) * 0.38;
    let color_floor = if hf.is_exponential { 0.02 } else { 0.08 };
    let mut color = [0, 1, 2].map(|k| {
        let c = if hf.color[k].is_finite() && hf.color[k] >= 0.0 {
            hf.color[k].min(1e6)
        } else {
            0.5
        };
        let raw = c * raw_scale;
        let rolled = raw / (1.0 + shoulder * raw);
        if rolled.is_finite() {
            rolled.clamp(color_floor, 1.08)
        } else {
            1.08
        }
    });
    let extinction_distance = if hf.extinction_distance.is_finite() && hf.extinction_distance > 0.0 {
        hf.extinction_distance.clamp(500.0, 10_000_000.0)
    } else {
        100_000.0
    };

    if hf.is_exponential {
        let density = (raw_density * 0.015).clamp(1e-6, 4e-4);
        let start = if hf.start_distance.is_finite() {
            hf.start_distance.clamp(0.0, 12_000.0)
        } else {
            0.0
        };
        let height_falloff = hf
            .height_falloff
            .filter(|f| f.is_finite() && *f >= 0.0)
            .map(|f| (f * 0.001).clamp(0.0, 0.005))
            .unwrap_or(DEFAULT_FOG_HEIGHT_FALLOFF);
        let max_opacity = hf
            .max_opacity
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 0.92))
            .unwrap_or_else(|| (density * 2_500.0).clamp(0.35, 0.85));
        return FogLayerParams {
            color,
            start,
            max_opacity,
            height,
            height_falloff,
            density,
            extinction_distance: extinction_distance.max(start),
            is_slab: false,
        };
    }

    if raw_density >= 5.0e-5 {
        let start = if hf.start_distance.is_finite() {
            hf.start_distance.clamp(0.0, 12_000.0)
        } else {
            0.0
        };
        let density = (raw_density * 0.72).clamp(5.0e-5, 3.2e-4);
        let max_opacity =
            (0.68 + smoothstep_f32(5.0e-5, 3.0e-4, raw_density) * 0.18).clamp(0.68, 0.86);
        if color[2] > 0.70 && color[2] > color[0] * 1.8 {
            color = [
                (color[0] * 0.88 + 0.012).clamp(color_floor, 1.6),
                (color[1] * 0.96 + 0.012).clamp(color_floor, 1.6),
                (color[2] * 1.55 + 0.060).clamp(color_floor, 2.2),
            ];
        }
        return FogLayerParams {
            color,
            start,
            max_opacity,
            height,
            height_falloff: DEFAULT_FOG_HEIGHT_FALLOFF,
            density,
            extinction_distance: extinction_distance.max(start),
            is_slab: true,
        };
    }

    let density_t = smoothstep_f32(8.0e-6, 2.0e-5, raw_density);
    let bright_t = smoothstep_f32(0.8, 2.0, raw_scale);
    let dense_t = (density_t * (0.55 + 0.45 * bright_t)).clamp(0.0, 1.0);
    let bright_mist_t = bright_t * smoothstep_f32(3.5e-6, 1.2e-5, raw_density);

    let raw_start = if hf.start_distance.is_finite() {
        hf.start_distance.clamp(500.0, 12_000.0)
    } else {
        4_000.0
    };
    let start_scale = if is_secondary {
        1.0
    } else {
        1.0 - 0.70 * dense_t - 0.15 * bright_mist_t * (1.0 - dense_t)
    };
    let start = (raw_start * start_scale).clamp(500.0, 12_000.0);

    let density_boost = 1.0 + 6.25 * dense_t + 1.5 * bright_mist_t * (1.0 - dense_t);
    let density = (raw_density * density_boost).clamp(1e-6, 1e-3);

    let base_max_opacity = (raw_density * 80_000.0).clamp(0.35, 0.72);
    let max_opacity =
        (base_max_opacity + 0.14 * dense_t + 0.06 * bright_mist_t * (1.0 - dense_t))
            .clamp(0.35, 0.86);

    FogLayerParams {
        color,
        start,
        max_opacity,
        height,
        height_falloff: DEFAULT_FOG_HEIGHT_FALLOFF,
        density,
        extinction_distance: extinction_distance.max(start),
        is_slab: true,
    }
}

impl FogParams {
    /// Distance/height fog disabled (`max_opacity = 0.0`).
    pub fn disabled() -> Self {
        Self {
            color: [0.45, 0.58, 0.74],
            start: 4_000.0,
            end: 24_000.0,
            max_opacity: 0.0,
            height: DEFAULT_FOG_HEIGHT,
            height_falloff: DEFAULT_FOG_HEIGHT_FALLOFF,
            density: 0.0,
            inscatter_strength: 0.0,
            is_slab: false,
            extinction_distance: 100_000_000.0,
            secondary: None,
            rim_color: None,
            lightmap_tint: None,
            sky_twilight_weight: 0.0,
            sky_time_of_day: None,
            aurora_intensity: 0.0,
            aurora_ribbon_phase: 0.0,
            star_visibility: 0.0,
            star_twinkle_phase: 0.0,
            cloud_brightness: 1.0,
            sunlit_horizon_glow: 0.0,
            tod_specular_tint: None,
            sdf_shadow_params: [-0.45, 10.0, 2.0],
            sky_brightness_override: None,
            sky_cloud_brightness_override: None,
            sky_sun_spot_brightness: 2.0,
            sky_cloud_cap_opacity_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
            sky_time_sec: 0.0,
            bl2_active_fog: None,
            bl2_active_fog2: None,
            has_scene_fog: false,
            raw_sky: None,
        }
    }

    /// Clean-room linear distance fog from `start` to `end` uu (`density = 0.0`).
    pub fn linear(color: [f32; 3], start: f32, end: f32, max_opacity: f32) -> Self {
        Self {
            color,
            start,
            end,
            max_opacity,
            height: DEFAULT_FOG_HEIGHT,
            height_falloff: 0.0,
            density: 0.0,
            inscatter_strength: 0.0,
            is_slab: false,
            extinction_distance: 100_000_000.0,
            secondary: None,
            ..Self::disabled()
        }
    }

    /// Clean-room UE3 Exponential Height Fog with reference plane `height` (world Z uu), vertical falloff
    /// `height_falloff`, base `density`, and directional sun inscattering (`0..=1`; UNVERIFIED).
    #[allow(clippy::too_many_arguments)]
    pub fn height_fog(
        color: [f32; 3],
        start: f32,
        density: f32,
        height: f32,
        height_falloff: f32,
        max_opacity: f32,
        inscatter_strength: f32,
    ) -> Self {
        Self {
            color,
            start,
            end: start + 25_000.0,
            max_opacity,
            height,
            height_falloff,
            density,
            inscatter_strength,
            is_slab: false,
            extinction_distance: 100_000_000.0_f32.max(start),
            secondary: None,
            ..Self::disabled()
        }
    }

    /// Derives single- or dual-layer UE3 Height Fog (`HeightFogComponent` or `ExponentialHeightFogComponent`)
    /// from `lights` and `exposure` (**UNVERIFIED** clean-room host calibration).
    pub fn from_scene(lights: &SceneLights, exposure: f32) -> Self {
        Self::from_scene_with_daynight(lights, exposure, None, None)
    }

    /// Zero-allocation stack-only [`FogParams`] builder supporting an optional live [`crate::daynight::DayNightSample`]
    /// and pre-computed `(sky_upper_linear, sky_lower_linear)` for the fallback sky-tinted fog case.
    fn from_scene_with_daynight(
        lights: &SceneLights,
        exposure: f32,
        sample: Option<&crate::daynight::DayNightSample>,
        sampled_sky: Option<([f32; 3], [f32; 3])>,
    ) -> Self {
        let exp = if exposure.is_finite() && exposure > 0.0 {
            exposure
        } else {
            1.0
        };
        let (layer0, layer1): (Option<HeightFogValues>, Option<HeightFogValues>) =
            if !lights.height_fogs.is_empty() {
                let target_idx = sample.and_then(|_| crate::daynight::target_height_fog_index(&lights.height_fogs));
                let l0 = lights.height_fogs.first().map(|hf| {
                    let v = HeightFogValues::from_height_fog(hf);
                    match (sample, target_idx) {
                        (Some(s), Some(0)) => v.with_daynight_sample(s),
                        _ => v,
                    }
                });
                let l1 = lights.height_fogs.get(1).map(|hf| {
                    let v = HeightFogValues::from_height_fog(hf);
                    match (sample, target_idx) {
                        (Some(s), Some(1)) => v.with_daynight_sample(s),
                        _ => v,
                    }
                });
                (l0, l1)
            } else if let Some(hf) = lights.height_fog.as_ref() {
                let mut v = HeightFogValues::from_height_fog(hf);
                if let Some(s) = sample
                    && !hf.kismet_activated
                    && !hf.is_exponential
                {
                    v = v.with_daynight_sample(s);
                }
                (Some(v), None)
            } else {
                (None, None)
            };

        if let Some(primary_hf) = layer0 {
            let l1 = calibrate_height_fog_layer_values(primary_hf, false);
            let secondary = layer1.map(|hf2| calibrate_height_fog_layer_values(hf2, true));
            // Exact BL2 active height-fog layers (`bEnabled = true`, `!kismet_activated`),
            // sorted descending by Height for disjoint `[H_{i+1}, H_i]` slabs (`ORACLE-LIVE-3`).
            let active_fogs = lights.active_height_fogs();
            let active_target =
                sample.and_then(|_| crate::daynight::target_height_fog_index(&active_fogs));
            let bl2_active_fog = active_fogs.first().map(|hf| {
                let mut v = HeightFogValues::from_height_fog(hf);
                if let (Some(s), Some(0)) = (sample, active_target) {
                    v = v.with_daynight_sample(s);
                }
                exact_height_fog_layer_values(v)
            });
            let bl2_active_fog2 = active_fogs.get(1).map(|hf| {
                let mut v = HeightFogValues::from_height_fog(hf);
                if let (Some(s), Some(1)) = (sample, active_target) {
                    v = v.with_daynight_sample(s);
                }
                exact_height_fog_layer_values(v)
            });
            return Self {
                color: l1.color,
                start: l1.start,
                end: l1.start + 25_000.0,
                max_opacity: l1.max_opacity,
                height: l1.height,
                height_falloff: l1.height_falloff,
                density: l1.density,
                inscatter_strength: DEFAULT_FOG_INSCATTER_STRENGTH,
                is_slab: l1.is_slab,
                extinction_distance: l1.extinction_distance,
                secondary,
                bl2_active_fog,
                bl2_active_fog2,
                has_scene_fog: true,
                ..Self::disabled()
            };
        }
        let color = match sampled_sky {
            Some((raw_upper, raw_lower)) => {
                let raw = [0, 1, 2].map(|k| (raw_upper[k] * 0.65 + raw_lower[k] * 0.35) * exp);
                let peak = raw[0].max(raw[1]).max(raw[2]);
                if peak > 0.02 && raw.iter().all(|c| c.is_finite()) {
                    raw.map(|c| c.clamp(0.08, 0.82))
                } else {
                    [0.45, 0.58, 0.74]
                }
            }
            None => match &lights.sky {
                Some(sky) => {
                    let raw = [0, 1, 2].map(|k| {
                        (sky.color[k] * sky.brightness * 0.65
                            + sky.lower_color[k] * sky.lower_brightness * 0.35)
                            * exp
                    });
                    let peak = raw[0].max(raw[1]).max(raw[2]);
                    if peak > 0.02 && raw.iter().all(|c| c.is_finite()) {
                        raw.map(|c| c.clamp(0.08, 0.82))
                    } else {
                        [0.45, 0.58, 0.74]
                    }
                }
                None => [0.45, 0.58, 0.74],
            },
        };
        Self::height_fog(
            color,
            3_500.0,
            1.4e-5,
            3_200.0,
            DEFAULT_FOG_HEIGHT_FALLOFF,
            0.60,
            DEFAULT_FOG_INSCATTER_STRENGTH,
        )
    }

    /// Clamps and replaces any non-finite field so GPU uniform packing never emits NaN or invalid bounds.
    pub fn sanitized(self) -> Self {
        let color = sanitize_rgb(self.color, [0.45, 0.58, 0.74]);
        let start = if self.start.is_finite() {
            self.start.max(0.0)
        } else {
            0.0
        };
        let end = if self.end.is_finite() {
            self.end.max(start)
        } else {
            start
        };
        let max_opacity = if self.max_opacity.is_finite() {
            self.max_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let height = if self.height.is_finite() {
            self.height
        } else {
            DEFAULT_FOG_HEIGHT
        };
        let height_falloff = if self.height_falloff.is_finite() {
            self.height_falloff.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let density = if self.density.is_finite() {
            self.density.clamp(0.0, 10.0)
        } else {
            0.0
        };
        let inscatter_strength = if self.inscatter_strength.is_finite() {
            self.inscatter_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let extinction_distance = if self.extinction_distance.is_finite() && self.extinction_distance > 0.0 {
            self.extinction_distance
        } else {
            100_000_000.0
        };
        let secondary = self.secondary.map(FogLayerParams::sanitized).filter(|l| l.max_opacity > 0.0);
        let rim_color = self.rim_color.and_then(sanitize_rim_color);
        let lightmap_tint = self.lightmap_tint.filter(|t| t.iter().all(|c| c.is_finite() && *c >= 0.0));
        let tod_specular_tint = self.tod_specular_tint.filter(|t| t.iter().all(|c| c.is_finite() && *c >= 0.0));
        let sdf_shadow_params = [
            if self.sdf_shadow_params[0].is_finite() { self.sdf_shadow_params[0] } else { -0.45 },
            if self.sdf_shadow_params[1].is_finite() && self.sdf_shadow_params[1] > 0.0 { self.sdf_shadow_params[1].clamp(1.0, 100.0) } else { 10.0 },
            if self.sdf_shadow_params[2].is_finite() && self.sdf_shadow_params[2] > 0.0 { self.sdf_shadow_params[2].clamp(0.25, 16.0) } else { 2.0 },
        ];
        let sky_twilight_weight = if self.sky_twilight_weight.is_finite() {
            self.sky_twilight_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let sky_time_of_day = self.sky_time_of_day.filter(|t| t.is_finite());
        let aurora_intensity = if self.aurora_intensity.is_finite() { self.aurora_intensity.clamp(0.0, 2.0) } else { 0.0 };
        let aurora_ribbon_phase = if self.aurora_ribbon_phase.is_finite() { self.aurora_ribbon_phase.rem_euclid(1.0) } else { 0.0 };
        let star_visibility = if self.star_visibility.is_finite() { self.star_visibility.clamp(0.0, 2.0) } else { 0.0 };
        let star_twinkle_phase = if self.star_twinkle_phase.is_finite() { self.star_twinkle_phase.rem_euclid(1.0) } else { 0.0 };
        let cloud_brightness = if self.cloud_brightness.is_finite() && self.cloud_brightness > 0.0 { self.cloud_brightness.clamp(0.0, 4.0) } else { 1.0 };
        let sunlit_horizon_glow = if self.sunlit_horizon_glow.is_finite() { self.sunlit_horizon_glow.clamp(0.0, 2.0) } else { 0.0 };
        Self {
            color,
            start,
            end,
            max_opacity,
            height,
            height_falloff,
            density,
            inscatter_strength,
            is_slab: self.is_slab,
            extinction_distance,
            secondary,
            rim_color,
            lightmap_tint,
            sky_twilight_weight,
            sky_time_of_day,
            aurora_intensity,
            aurora_ribbon_phase,
            star_visibility,
            star_twinkle_phase,
            cloud_brightness,
            sunlit_horizon_glow,
            tod_specular_tint,
            sdf_shadow_params,
            sky_brightness_override: self.sky_brightness_override.filter(|v| v.is_finite() && *v > 0.0),
            sky_cloud_brightness_override: self.sky_cloud_brightness_override.filter(|v| v.is_finite() && *v >= 0.0),
            sky_sun_spot_brightness: if self.sky_sun_spot_brightness.is_finite() && self.sky_sun_spot_brightness > 0.0 { self.sky_sun_spot_brightness } else { 2.0 },
            sky_cloud_cap_opacity_override: self.sky_cloud_cap_opacity_override.filter(|v| v.is_finite() && *v > 0.0),
            enable_aurora_override: self.enable_aurora_override.filter(|v| v.is_finite() && *v >= 0.0),
            sky_horizon_color_multiplier_override: self
                .sky_horizon_color_multiplier_override
                .filter(|rgb| rgb.iter().all(|c| c.is_finite() && *c >= 0.0)),
            sky_time_sec: if self.sky_time_sec.is_finite() { self.sky_time_sec } else { 0.0 },
            bl2_active_fog: self.bl2_active_fog.map(FogLayerParams::sanitized),
            bl2_active_fog2: self.bl2_active_fog2.map(FogLayerParams::sanitized),
            has_scene_fog: self.has_scene_fog,
            raw_sky: self.raw_sky.filter(|(u, l)| {
                u.iter().all(|c| c.is_finite() && *c >= 0.0) && l.iter().all(|c| c.is_finite() && *c >= 0.0)
            }),
        }
    }

    /// Evaluates exact BL2 `(transmittance, inscatter_rgb)` on CPU (mirroring `HEIGHT_FOG_SHADER`
    /// with `bEnabled` filtering, disjoint slabs `[H_{i+1}, H_i]`, sharp ceiling at `Height`,
    /// `ExtinctionDistance -> T = 0`, and `1 / ln(2)` classic inscattering; `basepass_fog_sky_spec.md` §4.1-4.2).
    pub fn eval_height_fog_transmittance_and_inscatter(
        &self,
        eye_z: f32,
        frag_z: f32,
        z_view: f32,
    ) -> (f32, [f32; 3]) {
        if !eye_z.is_finite() || !frag_z.is_finite() || !z_view.is_finite() || z_view <= 0.0 {
            return (1.0, [0.0; 3]);
        }
        let fog = self.sanitized();
        let raw_ue3_exp = fog.has_scene_fog;
        let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
            if fog.has_scene_fog {
                match fog.bl2_active_fog {
                    Some(l1) => (
                        l1.color,
                        l1.start,
                        l1.start + 25_000.0,
                        l1.max_opacity,
                        l1.density,
                        l1.height,
                        l1.height_falloff,
                        l1.extinction_distance,
                        l1.is_slab,
                        fog.bl2_active_fog2,
                    ),
                    None => return (1.0, [0.0; 3]),
                }
            } else {
                (
                    fog.color,
                    fog.start,
                    fog.end,
                    fog.max_opacity,
                    fog.density,
                    fog.height,
                    fog.height_falloff,
                    fog.extinction_distance,
                    fog.is_slab,
                    fog.secondary,
                )
            };
        let f2_active = sec_layer.is_some_and(|l2| l2.max_opacity > 0.0 && l2.density > 0.0);
        if p_max <= 0.0 && !f2_active {
            return (1.0, [0.0; 3]);
        }
        if p_dens <= 0.0 && !f2_active {
            let t = eval_exact_fog_layer_t_cpu(
                eye_z, frag_z, z_view, p_start, p_end, p_max, p_height,
                p_falloff, 0.0, false, p_ext, raw_ue3_exp,
            );
            let f = 1.0 - t;
            return (t, [p_col[0] * f, p_col[1] * f, p_col[2] * f]);
        }
        if let Some(l2) = sec_layer
            && f2_active
            && p_slab
            && l2.is_slab
        {
            let p_layer = FogLayerParams {
                color: p_col,
                start: p_start,
                max_opacity: p_max,
                height: p_height,
                height_falloff: p_falloff,
                density: p_dens,
                extinction_distance: p_ext,
                is_slab: true,
            };
            let (top, bot) = if l2.height > p_height { (l2, p_layer) } else { (p_layer, l2) };
            let t_top = eval_classic_slab_transmittance_cpu(
                eye_z, frag_z, z_view, bot.height, top.height, top.start, top.density, top.extinction_distance,
            );
            let t_bot = eval_classic_slab_transmittance_cpu(
                eye_z, frag_z, z_view, -262_144.0, bot.height, bot.start, bot.density, bot.extinction_distance,
            );
            let t_total = t_top * t_bot;
            let insc = if eye_z >= bot.height {
                [0, 1, 2].map(|k| {
                    HEIGHT_FOG_INV_LN2 * ((1.0 - t_top) * top.color[k] + t_top * (1.0 - t_bot) * bot.color[k])
                })
            } else {
                [0, 1, 2].map(|k| {
                    HEIGHT_FOG_INV_LN2 * ((1.0 - t_bot) * bot.color[k] + t_bot * (1.0 - t_top) * top.color[k])
                })
            };
            return (t_total, insc);
        }
        let t0 = eval_exact_fog_layer_t_cpu(
            eye_z, frag_z, z_view, p_start, p_end, p_max, p_height,
            p_falloff, p_dens, p_slab, p_ext, raw_ue3_exp,
        );
        let scale0 = if p_slab && p_dens > 0.0 { HEIGHT_FOG_INV_LN2 } else { 1.0 };
        let mut t_total = t0;
        let mut insc = [0, 1, 2].map(|k| scale0 * (1.0 - t0) * p_col[k]);
        if let Some(l2) = sec_layer
            && f2_active
        {
            let t1 = eval_exact_fog_layer_t_cpu(
                eye_z, frag_z, z_view, l2.start, l2.start + 25_000.0, l2.max_opacity, l2.height,
                l2.height_falloff, l2.density, l2.is_slab, l2.extinction_distance, raw_ue3_exp,
            );
            let scale1 = if l2.is_slab { HEIGHT_FOG_INV_LN2 } else { 1.0 };
            for k in 0..3 {
                insc[k] += t_total * scale1 * (1.0 - t1) * l2.color[k];
            }
            t_total *= t1;
        }
        (t_total, insc)
    }

    /// Legacy CPU mirror of single- or dual-layer height fog opacity factor `0..=max_opacity`
    /// (preserved for backwards-compatible tests; exact BL2 GPU rendering and exact CPU parity
    /// use [`Self::eval_height_fog_transmittance_and_inscatter`]).
    pub fn eval_height_fog_factor(&self, eye_z: f32, frag_z: f32, dist: f32) -> f32 {
        let fog = self.sanitized();
        let f1 = eval_legacy_fog_layer_cpu(
            eye_z, frag_z, dist, fog.start, fog.end, fog.max_opacity, fog.height,
            fog.height_falloff, fog.density, fog.is_slab, fog.extinction_distance,
        );
        match fog.secondary {
            Some(l2) if l2.max_opacity > 0.0 => {
                let f2 = eval_legacy_fog_layer_cpu(
                    eye_z, frag_z, dist, l2.start, l2.start + 25_000.0, l2.max_opacity,
                    l2.height, l2.height_falloff, l2.density, l2.is_slab, l2.extinction_distance,
                );
                let combined = 1.0 - (1.0 - f1) * (1.0 - f2);
                combined.clamp(0.0, fog.max_opacity.max(l2.max_opacity))
            }
            _ => f1,
        }
    }

    /// Clean-room CPU mirror of sky-dome horizon height-fog opacity `1.0 - T` along unit `ray_dir_z` (`-1..=1`).
    /// Uses exact BL2 ray-slab intersection over the virtual sky dome distance (zero `zenith_clear` hack!).
    pub fn eval_sky_horizon_fog_factor(&self, eye_z: f32, ray_dir_z: f32) -> f32 {
        if !eye_z.is_finite() || !ray_dir_z.is_finite() {
            return 0.0;
        }
        let fog = self.sanitized();
        let rz = ray_dir_z.clamp(-1.0, 1.0);
        let sky_dist = 100_000.0_f32;
        let sky_end_z = eye_z + rz * sky_dist;
        let (t, _) = fog.eval_height_fog_transmittance_and_inscatter(eye_z, sky_end_z, sky_dist);
        (1.0 - t).clamp(0.0, 1.0)
    }
}

impl Default for FogParams {
    fn default() -> Self {
        Self::disabled()
    }
}

/// The scene's light as the shader takes it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// The direction toward the sun (normalised in the shader).
    pub sun_direction: [f32; 3],
    /// Linear colour times brightness.
    pub sun: [f32; 3],
    /// The sky light's upper and lower hemispheres, linear colour times brightness.
    pub sky_upper: [f32; 3],
    pub sky_lower: [f32; 3],
    /// What the lit sum is multiplied by.
    pub exposure: f32,
    /// Shared linear distance fog (disabled by default in [`Lighting::viewer`]; UNVERIFIED).
    pub fog: FogParams,
}

impl Lighting {
    /// Stage 2's viewer constants: [`SUN_DIRECTION`], [`SUN`] and [`AMBIENT`] in both hemispheres, exposure 1,
    /// distance fog disabled.
    pub fn viewer() -> Lighting {
        Lighting {
            sun_direction: SUN_DIRECTION,
            sun: [SUN; 3],
            sky_upper: [AMBIENT; 3],
            sky_lower: [AMBIENT; 3],
            exposure: 1.0,
            fog: FogParams::disabled(),
        }
    }

    /// Returns a copy of this lighting preset with `fog` applied (preserving any existing `rim_color`
    /// and dynamic Day/Night `lightmap_tint` unless `fog` carries them).
    pub fn with_fog(mut self, mut fog: FogParams) -> Lighting {
        if fog.rim_color.is_none() {
            fog.rim_color = self.fog.rim_color;
        }
        if fog.lightmap_tint.is_none() {
            fog.lightmap_tint = self.fog.lightmap_tint;
            fog.sky_twilight_weight = self.fog.sky_twilight_weight;
        }
        if fog.tod_specular_tint.is_none() {
            fog.tod_specular_tint = self.fog.tod_specular_tint;
        }
        if fog.sdf_shadow_params == [-0.45, 10.0, 2.0] {
            fog.sdf_shadow_params = self.fog.sdf_shadow_params;
        }
        if fog.sky_brightness_override.is_none() {
            fog.sky_brightness_override = self.fog.sky_brightness_override;
        }
        if fog.sky_cloud_brightness_override.is_none() {
            fog.sky_cloud_brightness_override = self.fog.sky_cloud_brightness_override;
        }
        if (fog.sky_sun_spot_brightness - 2.0).abs() < 1e-6 {
            fog.sky_sun_spot_brightness = self.fog.sky_sun_spot_brightness;
        }
        if fog.sky_cloud_cap_opacity_override.is_none() {
            fog.sky_cloud_cap_opacity_override = self.fog.sky_cloud_cap_opacity_override;
        }
        if fog.enable_aurora_override.is_none() {
            fog.enable_aurora_override = self.fog.enable_aurora_override;
        }
        if fog.sky_horizon_color_multiplier_override.is_none() {
            fog.sky_horizon_color_multiplier_override =
                self.fog.sky_horizon_color_multiplier_override;
        }
        if fog.sky_time_sec == 0.0 {
            fog.sky_time_sec = self.fog.sky_time_sec;
        }
        if fog.raw_sky.is_none() {
            fog.raw_sky = self.fog.raw_sky;
        }
        if fog.sky_time_of_day.is_none() {
            fog.sky_time_of_day = self.fog.sky_time_of_day;
        }
        if fog.aurora_intensity == 0.0
            && fog.star_visibility == 0.0
            && fog.sunlit_horizon_glow == 0.0
            && (fog.cloud_brightness - 1.0).abs() < 1e-6
        {
            fog.aurora_intensity = self.fog.aurora_intensity;
            fog.aurora_ribbon_phase = self.fog.aurora_ribbon_phase;
            fog.star_visibility = self.fog.star_visibility;
            fog.star_twinkle_phase = self.fog.star_twinkle_phase;
            fog.cloud_brightness = self.fog.cloud_brightness;
            fog.sunlit_horizon_glow = self.fog.sunlit_horizon_glow;
        }
        self.fog = fog;
        self
    }

    /// Attaches [`crate::daynight::CelestialSkyState`] aurora, starfield, sunlit cloud brightness,
    /// and solar horizon glow parameters onto this [`Lighting`] preset (**UNVERIFIED**).
    pub fn with_celestial_sky(mut self, sky: &crate::daynight::CelestialSkyState) -> Lighting {
        self.fog.aurora_intensity = if sky.aurora_intensity.is_finite() { sky.aurora_intensity.clamp(0.0, 2.0) } else { 0.0 };
        self.fog.aurora_ribbon_phase = if sky.aurora_ribbon_phase.is_finite() { sky.aurora_ribbon_phase.rem_euclid(1.0) } else { 0.0 };
        self.fog.star_visibility = if sky.star_visibility.is_finite() { sky.star_visibility.clamp(0.0, 2.0) } else { 0.0 };
        self.fog.star_twinkle_phase = if sky.star_twinkle_phase.is_finite() { sky.star_twinkle_phase.rem_euclid(1.0) } else { 0.0 };
        self.fog.cloud_brightness = if sky.cloud_brightness.is_finite() && sky.cloud_brightness > 0.0 { sky.cloud_brightness.clamp(0.0, 4.0) } else { 1.0 };
        self.fog.sunlit_horizon_glow = if sky.sunlit_horizon_glow.is_finite() { sky.sunlit_horizon_glow.clamp(0.0, 2.0) } else { 0.0 };
        self
    }

    /// Returns the optional dynamic sky `Time_of_Day` override carried by this lighting preset (**UNVERIFIED**).
    pub fn sky_time_of_day(&self) -> Option<f32> {
        self.fog.sky_time_of_day.filter(|t| t.is_finite())
    }

    /// Returns a copy of this lighting preset with an explicit sky `Time_of_Day` override
    /// driving the sky dome strip column (`material.sky.x` / `globals.fog2_extra.z`; **UNVERIFIED**).
    pub fn with_sky_time_of_day(mut self, time_of_day: Option<f32>) -> Lighting {
        self.fog.sky_time_of_day = time_of_day.filter(|t| t.is_finite());
        self
    }

    /// Returns the optional cooked `PostProcessSettings.RimShader_Color` linear RGB tint carried by
    /// this lighting preset (**UNVERIFIED**).
    pub fn rim_color(&self) -> Option<[f32; 3]> {
        self.fog.rim_color.and_then(sanitize_rim_color)
    }

    /// Returns a copy of this lighting preset with `rim_color` (`RimShader_Color`) applied (**UNVERIFIED**).
    pub fn with_rim_color(mut self, rim_color: Option<[f32; 3]>) -> Lighting {
        self.fog.rim_color = rim_color.and_then(sanitize_rim_color);
        self
    }

    /// Returns a copy of this lighting preset with cooked `LightmassSettings` SDF `ShadowMap2D`
    /// decode parameters (`SdfShadowParameters` from `lightmap.rs`) applied.
    pub fn with_sdf_shadow_params(mut self, sdf: crate::lightmap::SdfShadowParameters) -> Lighting {
        let [px, py, pz] = [sdf.p_x, sdf.p_y, sdf.shadow_exponent];
        if px.is_finite() && py.is_finite() && pz.is_finite() {
            self.fog.sdf_shadow_params = [px, py, pz];
        }
        self
    }

    /// Converts this lighting + fog preset into [`TerrainLightingUniform`] so terrain matches static meshes.
    pub fn to_terrain_uniform(&self) -> TerrainLightingUniform {
        let fog = self.fog.sanitized();
        TerrainLightingUniform::from_lighting(self)
            .with_fog_params(&fog)
            .with_rim_color(self.rim_color())
    }

    /// Converts this lighting + fog preset into [`BspLightingUniform`] so BSP matches static meshes.
    pub fn to_bsp_uniform(&self) -> BspLightingUniform {
        let fog = self.fog.sanitized();
        BspLightingUniform::from_scene_lighting(self, BspFogParams::from_fog_params(&fog))
            .with_rim_color(self.rim_color())
    }

    /// From the packages' lights: the sun's colour times brightness along its direction, the sky light's two
    /// hemispheres (augmented with a sun-proportional outdoor sky/ground GI bounce floor so unlightmapped movable
    /// `InterpActor`s, BSP walls, and terrain slopes stay legible in shadow rather than collapsing when
    /// `Sun.Brightness >> SkyLight.Brightness`, matching UE3's missing `DynamicLightEnvironmentComponent` /
    /// `IndirectLightingCache`; **UNVERIFIED**), and clean-room horizon distance fog. The exposure maps the brightest
    /// raw direct sum (`sun + raw_upper`) to 1 so baked lightmaps stay calibrated. [`Lighting::viewer`] when the
    /// scene has no directional light.
    pub fn from_scene(lights: &SceneLights) -> Lighting {
        let Some(sun) = &lights.sun else {
            return Lighting::viewer();
        };
        let scale = |c: [f32; 3], b: f32| c.map(|v| v * b);
        let (raw_upper, raw_lower) = match &lights.sky {
            Some(s) => (
                scale(s.color, s.brightness),
                scale(s.lower_color, s.lower_brightness),
            ),
            None => ([0.0; 3], [0.0; 3]),
        };
        let sun_light = scale(sun.color, sun.brightness);
        let peak = (0..3)
            .map(|k| sun_light[k] + raw_upper[k])
            .fold(0.0f32, f32::max);
        let exposure = if peak > 0.0 && peak.is_finite() {
            1.0 / peak
        } else {
            1.0
        };
        let mut fog = FogParams::from_scene(lights, exposure);
        // Wire dominant lightmap D_tod and S_tod (`basepass_fog_sky_spec.md` §1.3) and SDF
        // ShadowMap2D parameters `(P_x, P_y, P_z)` (§1.5), plus raw cooked SkyLight (§1.4).
        // `daynight::compute_dominant_lightmap_tod` applies `B^2 / B_lm`; divide out the extra
        // `sun.brightness` factor when `sun.brightness > 1.0` so `D_tod` scales linearly
        // (`B / B_lm`), preventing 3x electric-cyan `DominantBouncemap` oversaturation on high-sun
        // maps like `Glacial_P` (`B = 3.0`) while staying exact at `B <= 1.0` (`UNVERIFIED` live).
        let (raw_d_tod, s_tod) = lights.dominant_lightmap_tod();
        let d_tod = normalize_dominant_lightmap_tod(raw_d_tod, sun.brightness);
        fog.lightmap_tint = Some(d_tod);
        fog.tod_specular_tint = Some(s_tod);
        fog.sdf_shadow_params = lights.sun_tod.sdf_shadow_params();
        fog.raw_sky = Some((raw_upper, raw_lower));
        if let Some(sm) = lights.sky_matinee {
            fog.sky_brightness_override = sm.sky_brightness;
            fog.sky_cloud_brightness_override = sm.cloud_brightness;
            fog.sky_cloud_cap_opacity_override = sm.cloud_cap_opacity;
            if let Some(spot) = sm.sun_spot_brightness {
                fog.sky_sun_spot_brightness = spot;
            }
            if let Some(tod) = sm.sky_time_of_day {
                fog.sky_time_of_day = Some(tod);
            }
            if let Some(a) = sm.enable_aurora {
                fog.aurora_intensity = a.clamp(0.0, 2.0);
                fog.enable_aurora_override = Some(a.clamp(0.0, 2.0));
            }
        }
        // Note: `ext.moon_horizon_color_multiplier` belongs to the `Moon` Matinee group (values
        // `14.0` daytime / `71.3` sunset) and must NOT override `Mat_SkyTimeOfDay_Master`'s cooked
        // `Horizion_track_color_multiplier` (`0.201` in `Mati_Sky_Dynamic_INST`); leave
        // `sky_horizon_color_multiplier_override` unset so the sky dome keeps its cooked value.
        let (sky_upper, sky_lower) =
            calibrate_outdoor_gi_hemisphere(sun_light, raw_upper, raw_lower);
        let rim_color = lights
            .post_process
            .as_ref()
            .and_then(|pp| pp.rim_shader_color)
            .and_then(sanitize_rim_color);
        let mut out = Lighting {
            sun_direction: sun.toward(),
            sun: sun_light,
            sky_upper,
            sky_lower,
            exposure,
            fog,
        }
        .with_rim_color(rim_color);
        if let Some(celestial) = &lights.celestial_sky {
            out = out.with_celestial_sky(celestial);
            if let Some(a) = lights.sky_matinee.and_then(|sm| sm.enable_aurora) {
                out.fog.aurora_intensity = a.clamp(0.0, 2.0);
            }
        }
        out
    }

    /// Re-evaluates [`Lighting`] from `lights` with a live [`crate::daynight::DayNightSample`]
    /// applied on the stack (**zero heap allocations**), updating exact `D_tod`/`S_tod`,
    /// `SkyLight`, and `HeightFog` while preserving `rim_color` and Matinee sky overrides
    /// (**UNVERIFIED** live runtime progression).
    pub fn with_daynight_sample(
        &self,
        lights: &SceneLights,
        sample: &crate::daynight::DayNightSample,
    ) -> Lighting {
        let Some(sun) = &lights.sun else {
            return *self;
        };
        let finite_rgb = |opt: Option<[f32; 3]>, fallback: [f32; 3]| match opt {
            Some(rgb) if rgb.iter().all(|c| c.is_finite()) => {
                [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]
            }
            _ => fallback,
        };
        let finite_nonneg = |opt: Option<f32>, fallback: f32| match opt {
            Some(v) if v.is_finite() && v >= 0.0 => v,
            _ => fallback,
        };
        let scale = |c: [f32; 3], b: f32| c.map(|v| v * b);

        let sun_color = finite_rgb(sample.sun_color, sun.color);
        let sun_brightness = finite_nonneg(sample.sun_brightness, sun.brightness);
        let sun_light = scale(sun_color, sun_brightness);

        let (raw_upper, raw_lower, sampled_sky) = match &lights.sky {
            Some(s) => {
                let uc = finite_rgb(sample.sky_upper_color, s.color);
                let ub = finite_nonneg(sample.sky_upper_brightness, s.brightness);
                let lc = finite_rgb(sample.sky_lower_color, s.lower_color);
                let lb = finite_nonneg(sample.sky_lower_brightness, s.lower_brightness);
                let u = scale(uc, ub);
                let l = scale(lc, lb);
                (u, l, Some((u, l)))
            }
            None => ([0.0; 3], [0.0; 3], None),
        };

        let peak = (0..3)
            .map(|k| sun_light[k] + raw_upper[k])
            .fold(0.0f32, f32::max);
        let exposure = if peak > 0.0 && peak.is_finite() {
            1.0 / peak
        } else {
            1.0
        };
        let mut fog = FogParams::from_scene_with_daynight(lights, exposure, Some(sample), sampled_sky);
        let (raw_d_tod, s_tod) = lights.sun_tod.dominant_lightmap_tod(sun_brightness);
        let d_tod = normalize_dominant_lightmap_tod(raw_d_tod, sun_brightness);
        fog.lightmap_tint = Some(d_tod);
        fog.tod_specular_tint = Some(s_tod);
        fog.sdf_shadow_params = lights.sun_tod.sdf_shadow_params();
        fog.raw_sky = Some((raw_upper, raw_lower));
        fog.sky_brightness_override = self.fog.sky_brightness_override;
        fog.sky_cloud_brightness_override = self.fog.sky_cloud_brightness_override;
        fog.sky_sun_spot_brightness = self.fog.sky_sun_spot_brightness;
        fog.sky_cloud_cap_opacity_override = self.fog.sky_cloud_cap_opacity_override;
        fog.enable_aurora_override = self.fog.enable_aurora_override;
        fog.sky_horizon_color_multiplier_override = self.fog.sky_horizon_color_multiplier_override;
        fog.sky_time_sec = self.fog.sky_time_sec;
        fog.sky_time_of_day = self.fog.sky_time_of_day;
        let (sky_upper, sky_lower) =
            calibrate_outdoor_gi_hemisphere(sun_light, raw_upper, raw_lower);
        let rim_color = lights
            .post_process
            .as_ref()
            .and_then(|pp| pp.rim_shader_color)
            .and_then(sanitize_rim_color)
            .or_else(|| self.rim_color());
        let mut out = Lighting {
            sun_direction: sun.toward(),
            sun: sun_light,
            sky_upper,
            sky_lower,
            exposure,
            fog,
        }
        .with_rim_color(rim_color);
        if let Some(celestial) = &lights.celestial_sky {
            out = out.with_celestial_sky(celestial);
        } else {
            out.fog.aurora_intensity = self.fog.aurora_intensity;
            out.fog.aurora_ribbon_phase = self.fog.aurora_ribbon_phase;
            out.fog.star_visibility = self.fog.star_visibility;
            out.fog.star_twinkle_phase = self.fog.star_twinkle_phase;
            out.fog.cloud_brightness = self.fog.cloud_brightness;
            out.fog.sunlit_horizon_glow = self.fog.sunlit_horizon_glow;
        }
        out
    }
}

/// Linear Rec.601 luminance helper for sky/sun indirect hemisphere calibration.
fn linear_luma(rgb: [f32; 3]) -> f32 {
    0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]
}

/// Normalizes `rgb` to unit luminance with per-channel saturation guard (`[0.25, 2.2]`), or returns `fallback`.
fn unit_luma_tint(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return fallback;
    }
    let luma = linear_luma(rgb);
    if !luma.is_finite() || luma <= 1e-4 {
        return fallback;
    }
    let clamped = rgb.map(|c| (c / luma).clamp(0.25, 2.2));
    let clamped_luma = linear_luma(clamped);
    if clamped_luma.is_finite() && clamped_luma > 1e-4 {
        clamped.map(|c| c / clamped_luma)
    } else {
        fallback
    }
}

/// Sky/ground GI hemisphere lift for unlightmapped movers (`LightMode::None`; exact lightmapped
/// BasePass uses raw cooked `SkyLight` via `FogParams.raw_sky`).
fn calibrate_outdoor_gi_hemisphere(
    sun: [f32; 3],
    raw_upper: [f32; 3],
    raw_lower: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    calibrate_outdoor_gi_hemisphere_with_fog(sun, raw_upper, raw_lower, None)
}

fn calibrate_outdoor_gi_hemisphere_with_fog(
    sun: [f32; 3],
    raw_upper: [f32; 3],
    raw_lower: [f32; 3],
    fog_color: Option<[f32; 3]>,
) -> ([f32; 3], [f32; 3]) {
    if !sun.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return (raw_upper, raw_lower);
    }
    let sun_luma = linear_luma(sun);
    if !sun_luma.is_finite() || sun_luma <= 1e-4 {
        return (raw_upper, raw_lower);
    }
    let sun_tint = unit_luma_tint(sun, [1.0, 1.0, 1.0]);

    let lower_is_cool = raw_lower.iter().all(|c| c.is_finite() && *c >= 0.0)
        && raw_lower[2] > raw_lower[0] * 1.15
        && raw_lower[2] > 1e-4;
    let fog_is_bright_cool = fog_color.is_some_and(|fc| {
        fc.iter().all(|c| c.is_finite() && *c >= 0.0)
            && fc[2] > 0.65
            && fc[2] > fc[0] * 1.20
    });
    let is_cool_snow_gi = lower_is_cool || fog_is_bright_cool;

    let raw_upper_luma = linear_luma(raw_upper).max(0.0);
    let min_upper_luma = sun_luma * MIN_SKY_UPPER_SUN_RATIO;
    let sky_upper = if raw_upper_luma < min_upper_luma {
        let sky_tint = unit_luma_tint(raw_upper, DEFAULT_SKY_GI_TINT);
        let bounce_tint = unit_luma_tint(
            [0, 1, 2].map(|k| 0.35 * sky_tint[k] + 0.65 * sun_tint[k]),
            DEFAULT_SKY_GI_TINT,
        );
        let deficit = min_upper_luma - raw_upper_luma;
        [0, 1, 2].map(|k| raw_upper[k] + bounce_tint[k] * deficit)
    } else {
        raw_upper
    };

    let raw_lower_luma = linear_luma(raw_lower).max(0.0);
    let min_lower_luma = sun_luma * MIN_SKY_LOWER_SUN_RATIO;
    let sky_lower = if raw_lower_luma < min_lower_luma {
        let bounce_tint = if is_cool_snow_gi {
            // Cool arctic snow ground bounce: derive chromaticity from the scene's own cool sky/fog
            // instead of warm desert brown DEFAULT_GROUND_GI_TINT (live Glacial_P parity; UNVERIFIED).
            let cool_ref = fog_color
                .filter(|fc| fc.iter().all(|c| c.is_finite() && *c >= 0.0) && linear_luma(*fc) > 1e-4)
                .map(|fc| unit_luma_tint(fc, COOL_SNOW_GROUND_GI_TINT))
                .unwrap_or_else(|| unit_luma_tint(raw_upper, COOL_SNOW_GROUND_GI_TINT));
            let ground_tint = unit_luma_tint(raw_lower, cool_ref);
            unit_luma_tint(
                [0, 1, 2].map(|k| 0.65 * ground_tint[k] + 0.35 * cool_ref[k]),
                COOL_SNOW_GROUND_GI_TINT,
            )
        } else {
            let ground_tint = unit_luma_tint(raw_lower, DEFAULT_GROUND_GI_TINT);
            unit_luma_tint(
                [0, 1, 2].map(|k| 0.60 * ground_tint[k] + 0.40 * sun_tint[k]),
                DEFAULT_GROUND_GI_TINT,
            )
        };
        let deficit = min_lower_luma - raw_lower_luma;
        [0, 1, 2].map(|k| raw_lower[k] + bounce_tint[k] * deficit)
    } else {
        raw_lower
    };

    (sky_upper, sky_lower)
}

/// How a batch is drawn, in frame order: the sky first, then opaque (depth pre-pass + `Equal` color
/// pass), then alpha-tested masked (`GreaterEqual` with depth writes), then the blended ones back to front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Pass {
    Sky,
    Opaque,
    Masked,
    Translucent,
    Additive,
    Modulate,
}

impl Pass {
    fn of(slot: Option<&MaterialSlot>) -> Pass {
        match slot {
            Some(s) if s.sky.is_some() => Pass::Sky,
            Some(s) => match s.blend {
                Blend::Masked => Pass::Masked,
                Blend::Translucent => Pass::Translucent,
                Blend::Additive => Pass::Additive,
                Blend::Modulate => Pass::Modulate,
                _ => Pass::Opaque,
            },
            None => Pass::Opaque,
        }
    }

    fn blended(self) -> bool {
        matches!(self, Pass::Translucent | Pass::Additive | Pass::Modulate)
    }

    /// The shader's alpha mode: 0 opaque, 1 translucent (alpha kept), 2 additive, 3 modulate.
    fn alpha_mode(self) -> f32 {
        match self {
            Pass::Translucent => 1.0,
            Pass::Additive => 2.0,
            Pass::Modulate => 3.0,
            _ => 0.0,
        }
    }

    fn to_sm3_pass(self) -> Sm3PassKind {
        match self {
            Pass::Sky => Sm3PassKind::Sky,
            Pass::Opaque => Sm3PassKind::Opaque,
            Pass::Masked => Sm3PassKind::Masked,
            Pass::Translucent => Sm3PassKind::Translucent,
            Pass::Additive => Sm3PassKind::Additive,
            Pass::Modulate => Sm3PassKind::Modulate,
        }
    }
}

/// Bytes of one material uniform: colour/tint, parameters, sky inputs, flags (incl. normal & rim strength),
/// emissive colour (+ has_specular_map), specular colour + power, world-up snow top-coating, and 10 extended
/// W8-4 master-material/decal `vec4<f32>` rows (17 x vec4 = 272 bytes, 16-byte aligned).
const MATERIAL_BYTES: u64 = 272;

#[derive(Debug, Clone, Copy, Default)]
struct ExtraTexAvailability {
    has_mw_masks: bool,
    has_rocks_snow: bool,
    has_rocks_noise: bool,
    has_igloo_snow: bool,
}

/// A slot's uniform (the shader's `Material`).
fn material_bytes(
    slot: Option<&MaterialSlot>,
    pass: Pass,
    normal_strength: f32,
    emissive_color: [f32; 3],
    has_specular_map: bool,
) -> Vec<u8> {
    material_bytes_with_extras(
        slot,
        pass,
        normal_strength,
        emissive_color,
        has_specular_map,
        None,
        ExtraTexAvailability::default(),
    )
}

/// Whether `slot_path` identifies `Master_ArauraBorealis` / `Mat_Aurora` 3D sky aurora ribbons.
fn is_borealis_aurora_slot(slot_path: &str) -> bool {
    let lower = slot_path.to_ascii_lowercase();
    lower.contains("arauraborealis") || lower.contains("auroraborealis") || lower.ends_with(".mat_aurora")
}

/// A slot's uniform (the shader's `Material`), optionally overriding the sky strip column `material.sky.x`
/// when `sky_time_of_day` is `Some(t)`. For `Pass::Sky`, `has_specular_map` carries `has_sky_masks`
/// (`Masks` / `Sky_Multi2` bound in `emissive_map`).
fn material_bytes_with_sky_time_of_day(
    slot: Option<&MaterialSlot>,
    pass: Pass,
    normal_strength: f32,
    emissive_color: [f32; 3],
    has_specular_map: bool,
    sky_time_of_day: Option<f32>,
) -> Vec<u8> {
    material_bytes_with_extras(
        slot,
        pass,
        normal_strength,
        emissive_color,
        has_specular_map,
        sky_time_of_day,
        ExtraTexAvailability::default(),
    )
}

fn material_bytes_with_extras(
    slot: Option<&MaterialSlot>,
    pass: Pass,
    normal_strength: f32,
    emissive_color: [f32; 3],
    has_specular_map: bool,
    sky_time_of_day: Option<f32>,
    extras_tex: ExtraTexAvailability,
) -> Vec<u8> {
    let mut v = [0f32; (MATERIAL_BYTES / 4) as usize];
    // Constant colour for untextured constant slots; otherwise diffuse_tint multiplier (avoiding double-tinting).
    let color = slot
        .and_then(|s| s.constant)
        .map(|c| sanitize_rgb(c, [1.0, 1.0, 1.0]))
        .unwrap_or_else(|| {
            slot.map(|s| sanitize_rgb(s.diffuse_tint, [1.0, 1.0, 1.0]))
                .unwrap_or([1.0, 1.0, 1.0])
        });
    v[..3].copy_from_slice(&color);
    v[3] = 1.0;
    let is_unlit = slot.is_some_and(|s| s.unlit || s.sky.is_some()) || pass == Pass::Sky;
    let allow_fog = slot.is_none_or(|s| !(s.specular_power.is_finite() && s.specular_power < 0.0));
    if let Some(s) = slot {
        v[4] = s.clip;
        v[5] = f32::from(u8::from(s.unlit || s.sky.is_some()));
        v[6] = f32::from(u8::from(s.blend == Blend::Masked));
        v[7] = pass.alpha_mode();
        if let Some(sky) = &s.sky {
            v[8] = sky_time_of_day
                .and_then(normalize_sky_time_column)
                .unwrap_or_else(|| sky.column());
            v[9] = sky.sky_brightness;
            v[10] = sky.cloud_brightness;
            v[11] = sky.effective_cloud_cap_opacity();
            v[12] = 1.0;
            v[13] = SKY_HORIZON_ROW;
        } else {
            if !allow_fog {
                // Non-sky materials never read `material.sky.w` for cloud opacity; pack `1.0` to bypass height fog (UNVERIFIED).
                v[11] = 1.0;
            }
            let (_, is_master_world_vcolor) =
                crate::material::unpack_specular_power_and_master_world(s.specular_power);
            let mut mat_flags = crate::material::material_shader_flags_for_slot(
                &s.path,
                s.blend,
                is_unlit,
                &s.diffuse,
                is_master_world_vcolor,
            );
            if is_borealis_aurora_slot(&s.path) {
                mat_flags |= MATERIAL_FLAG_BOREALIS_AURORA;
            }
            if s.blend == Blend::Masked && is_menumap_foliage_slot(&s.path) {
                mat_flags |= MATERIAL_FLAG_FOLIAGE_LUMA_MASK;
            }
            if let Some(extra) = s.extra.as_deref() {
                if let Some(decal) = extra.decal_spec {
                    mat_flags |= MATERIAL_FLAG_DECAL_SPEC;
                    // Clear legacy charcoal-alpha grafitto bit so exact BLEND_Modulate / BLEND_Translucent
                    // DecalMaterialSpec takes precedence cleanly.
                    mat_flags &= !16u32;
                    match decal.channel_mode {
                        crate::draw::DecalChannelMode::Rgb => {
                            v[28] = 0.0;
                        }
                        crate::draw::DecalChannelMode::BlueChannel => {
                            v[28] = 1.0;
                        }
                        crate::draw::DecalChannelMode::GreenChannelNeutralLerp { neutral_lerp } => {
                            v[28] = 2.0;
                            v[30] = neutral_lerp[0];
                            v[31] = neutral_lerp[1];
                            v[32] = neutral_lerp[2];
                        }
                        crate::draw::DecalChannelMode::RgbPlusBrightness { brightness } => {
                            v[28] = 3.0;
                            v[29] = if brightness.is_finite() { brightness } else { 0.2 };
                        }
                        crate::draw::DecalChannelMode::TranslucentRedAlpha {
                            diffuse_scale,
                            alpha_scale,
                        } => {
                            v[28] = 4.0;
                            v[29] = if alpha_scale.is_finite() { alpha_scale } else { 1.0 };
                            v[33] = diffuse_scale[0];
                            v[34] = diffuse_scale[1];
                            v[35] = diffuse_scale[2];
                        }
                        crate::draw::DecalChannelMode::TranslucentConstantRedAlpha {
                            constant_diffuse,
                            alpha_scale,
                        } => {
                            v[28] = 5.0;
                            v[29] = if alpha_scale.is_finite() { alpha_scale } else { 1.0 };
                            v[30] = constant_diffuse[0];
                            v[31] = constant_diffuse[1];
                            v[32] = constant_diffuse[2];
                        }
                    }
                } else if let Some(igloo) = &extra.master_igloo_walls {
                    mat_flags |= MATERIAL_FLAG_MASTER_IGLOO_WALLS;
                    v[28] = igloo.diffuse_uv_scale[0];
                    v[29] = igloo.diffuse_uv_scale[1];
                    v[30] = igloo.diffuse_multiplier;
                    v[31] = if extras_tex.has_igloo_snow { 1.0 } else { 0.0 };
                    v[32] = igloo.diffuse_color[0];
                    v[33] = igloo.diffuse_color[1];
                    v[34] = igloo.diffuse_color[2];
                    v[35] = if igloo.has_internal_glow { 1.0 } else { 0.0 };
                    v[36] = igloo.internal_glow_color[0];
                    v[37] = igloo.internal_glow_color[1];
                    v[38] = igloo.internal_glow_color[2];
                    v[39] = igloo.internal_glow_radius_scale;
                } else if let Some(rocks) = &extra.master_rocks {
                    mat_flags |= MATERIAL_FLAG_MASTER_ROCKS;
                    v[28] = rocks.snow_uv_scale * crate::material::MASTER_ROCKS_SNOW_UV_BASE_SCALE;
                    v[29] = rocks.snow_noise_uv_scale * crate::material::MASTER_ROCKS_NOISE_UV_BASE_SCALE;
                    v[30] = rocks.slope_exponent;
                    v[31] = rocks.slope_scale;
                    v[32] = rocks.snow_color[0];
                    v[33] = rocks.snow_color[1];
                    v[34] = rocks.snow_color[2];
                    v[35] = if rocks.enable_snow_on_top { 1.0 } else { 0.0 };
                    v[36] = rocks.snow_amount[0];
                    v[37] = rocks.snow_amount[1];
                    v[38] = rocks.snow_amount[2];
                    v[39] = if rocks.noise_channel.r {
                        0.0
                    } else if rocks.noise_channel.g {
                        1.0
                    } else if rocks.noise_channel.a {
                        3.0
                    } else {
                        2.0
                    };
                    v[40] = rocks.snow_noise_mod[0];
                    v[41] = rocks.snow_noise_mod[1];
                    v[42] = rocks.diff_uv_mod[0];
                    v[43] = rocks.diff_uv_mod[1];
                    v[44] = rocks.normal_uv_mod[0];
                    v[45] = rocks.normal_uv_mod[1];
                    v[46] = rocks.normal_mod[0];
                    v[47] = rocks.normal_mod[1];
                    v[48] = rocks.normal_mod[2];
                    v[49] = if extras_tex.has_rocks_snow { 1.0 } else { 0.0 };
                    v[50] = if extras_tex.has_rocks_noise { 1.0 } else { 0.0 };
                    v[51] = if rocks.enable_height_fade { 1.0 } else { 0.0 };
                    v[52] = rocks.fade_width;
                    v[53] = rocks.fade_height;
                } else if let Some(mw) = &extra.master_world_colorize {
                    mat_flags |= MATERIAL_FLAG_MASTER_WORLD_COLORIZE;
                    v[28] = mw.midtone_a[0];
                    v[29] = mw.midtone_a[1];
                    v[30] = mw.midtone_a[2];
                    v[31] = mw.highlights_intensity;
                    v[32] = mw.hilight_a[0];
                    v[33] = mw.hilight_a[1];
                    v[34] = mw.hilight_a[2];
                    v[35] = mw.shadows_intensity;
                    v[36] = mw.shadow_a[0];
                    v[37] = mw.shadow_a[1];
                    v[38] = mw.shadow_a[2];
                    v[39] = if extras_tex.has_mw_masks { 1.0 } else { 0.0 };
                    v[40] = mw.midtone_b[0];
                    v[41] = mw.midtone_b[1];
                    v[42] = mw.midtone_b[2];
                    v[44] = mw.hilight_b[0];
                    v[45] = mw.hilight_b[1];
                    v[46] = mw.hilight_b[2];
                    v[48] = mw.shadow_b[0];
                    v[49] = mw.shadow_b[1];
                    v[50] = mw.shadow_b[2];
                    v[52] = mw.midtone_c[0];
                    v[53] = mw.midtone_c[1];
                    v[54] = mw.midtone_c[2];
                    v[56] = mw.hilight_c[0];
                    v[57] = mw.hilight_c[1];
                    v[58] = mw.hilight_c[2];
                    v[60] = mw.shadow_c[0];
                    v[61] = mw.shadow_c[1];
                    v[62] = mw.shadow_c[2];
                }
            }
            v[13] = mat_flags as f32;
        }
        v[14] = if pass == Pass::Sky {
            if s.sky.is_some() && is_menumap_sky_slot(&s.path) {
                1.0
            } else {
                0.0
            }
        } else if !normal_strength.is_finite() {
            0.0
        } else {
            normal_strength.max(0.0)
        };
    }
    v[15] = if is_unlit { 0.0 } else { DEFAULT_RIM_STRENGTH };
    let emis = if pass == Pass::Sky {
        [0.0; 3]
    } else {
        sanitize_rgb(emissive_color, [0.0; 3])
    };
    v[16] = emis[0];
    v[17] = emis[1];
    v[18] = emis[2];
    v[19] = if pass != Pass::Sky && !is_unlit && has_specular_map { 1.0 } else { 0.0 };
    let spec_color = if is_unlit {
        [0.0; 3]
    } else {
        slot.map(|s| sanitize_rgb(s.specular_color, DEFAULT_DIELECTRIC_SPECULAR_COLOR))
            .unwrap_or(DEFAULT_DIELECTRIC_SPECULAR_COLOR)
    };
    let spec_power = slot
        .map(|s| crate::material::unpack_specular_power_and_master_world(s.specular_power).0)
        .unwrap_or(DEFAULT_SPECULAR_POWER);
    v[20] = spec_color[0];
    v[21] = spec_color[1];
    v[22] = spec_color[2];
    v[23] = if pass == Pass::Sky {
        if has_specular_map { 1.0 } else { 0.0 }
    } else {
        spec_power
    };
    let snow = if is_unlit {
        [0.0; 4]
    } else {
        slot.map(|s| {
            let rgb = sanitize_rgb([s.snow_overlay[0], s.snow_overlay[1], s.snow_overlay[2]], [0.0; 3]);
            let cov = if s.snow_overlay[3].is_finite() && s.snow_overlay[3] > 0.0 {
                s.snow_overlay[3].clamp(0.0, 2.0)
            } else {
                0.0
            };
            [rgb[0], rgb[1], rgb[2], cov]
        })
        .unwrap_or([0.0; 4])
    };
    v[24] = snow[0];
    v[25] = snow[1];
    v[26] = snow[2];
    v[27] = snow[3];
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// Computes an enclosing bounding sphere `(center, radius)` from a finite ordered AABB `(min, max)`.
/// Returns `None` if any coordinate is non-finite or unordered.
pub(crate) fn aabb_bounding_sphere(min: [f32; 3], max: [f32; 3]) -> Option<([f32; 3], f32)> {
    if !min.iter().all(|c| c.is_finite())
        || !max.iter().all(|c| c.is_finite())
        || min[0] > max[0]
        || min[1] > max[1]
        || min[2] > max[2]
    {
        return None;
    }
    let cx = 0.5 * (f64::from(min[0]) + f64::from(max[0]));
    let cy = 0.5 * (f64::from(min[1]) + f64::from(max[1]));
    let cz = 0.5 * (f64::from(min[2]) + f64::from(max[2]));
    let hx = 0.5 * (f64::from(max[0]) - f64::from(min[0]));
    let hy = 0.5 * (f64::from(max[1]) - f64::from(min[1]));
    let hz = 0.5 * (f64::from(max[2]) - f64::from(min[2]));
    let radius = sqrt_f64(hx * hx + hy * hy + hz * hz);
    let center = [cx as f32, cy as f32, cz as f32];
    let r = radius as f32;
    if center.iter().all(|c| c.is_finite()) && r.is_finite() && r >= 0.0 {
        Some((center, r))
    } else {
        None
    }
}

/// Returns `true` when a static bounding sphere `(center, radius)` is tiny and far enough from `eye`
/// to be skipped by conservative detail culling (**UNVERIFIED** host performance heuristic).
///
/// Conservatively returns `false` (keep visible) on non-finite inputs, zero/negative thresholds,
/// or whenever the sphere lies within `min_cull_dist_uu` of `eye`.
pub fn should_cull_tiny_detail_sphere(
    center: [f32; 3],
    radius: f32,
    eye: [f32; 3],
    min_cull_dist_uu: f32,
    tan_threshold: f32,
) -> bool {
    if !center.iter().all(|c| c.is_finite())
        || !eye.iter().all(|c| c.is_finite())
        || !radius.is_finite()
        || radius < 0.0
        || !min_cull_dist_uu.is_finite()
        || min_cull_dist_uu < 0.0
        || !tan_threshold.is_finite()
        || tan_threshold <= 0.0
    {
        return false;
    }
    let dx = f64::from(center[0]) - f64::from(eye[0]);
    let dy = f64::from(center[1]) - f64::from(eye[1]);
    let dz = f64::from(center[2]) - f64::from(eye[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    let r = f64::from(radius);
    let min_d = f64::from(min_cull_dist_uu) + r;
    let min_d_sq = min_d * min_d;
    let t = f64::from(tan_threshold);
    let t_sq = t * t;
    if !dist_sq.is_finite() || !min_d_sq.is_finite() || !t_sq.is_finite() {
        return false;
    }
    dist_sq > min_d_sq && (r * r) < dist_sq * t_sq
}

/// Six clip-space frustum planes extracted via the Gribb-Hartmann method for `wgpu` clip space
/// (`x in [-w, w]`, `y in [-w, w]`, `z in [0, w]`), supporting both reverse-Z infinite perspective
/// ([`crate::frame::perspective_reverse_z_infinite`]) and finite reverse-Z perspective
/// ([`crate::frame::perspective_reverse_z`]).
///
/// Each plane `(a, b, c, d)` defines the inside half-space `a * x + b * y + c * z + d >= 0`.
/// Any non-finite matrix or AABB/sphere coordinate disables culling conservatively (returns `true`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frustum {
    planes: [[f64; 4]; 6],
    /// Precomputed `sqrt(a^2 + b^2 + c^2)` per plane (`0.0` for degenerate/zero-normal planes)
    /// so [`Frustum::intersects_sphere`] avoids per-sphere square roots.
    plane_norms: [f64; 6],
    valid: bool,
}

impl Frustum {
    /// Extracts the six clip-space frustum planes from a column-major `view_proj` matrix
    /// (`Mat4::cols[col][row]`).
    pub fn from_view_proj(view_proj: &Mat4) -> Frustum {
        if !view_proj.is_finite() {
            return Frustum {
                planes: [[0.0; 4]; 6],
                plane_norms: [0.0; 6],
                valid: false,
            };
        }
        let row = |r: usize| -> [f64; 4] {
            [
                f64::from(view_proj.cols[0][r]),
                f64::from(view_proj.cols[1][r]),
                f64::from(view_proj.cols[2][r]),
                f64::from(view_proj.cols[3][r]),
            ]
        };
        let r0 = row(0);
        let r1 = row(1);
        let r2 = row(2);
        let r3 = row(3);
        let add = |a: [f64; 4], b: [f64; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
        let sub = |a: [f64; 4], b: [f64; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
        // wgpu clip space: -w <= x <= w, -w <= y <= w, 0 <= z <= w (reverse-Z: near is z = w, far is z = 0).
        let planes = [
            add(r3, r0), // Left:   w + x >= 0
            sub(r3, r0), // Right:  w - x >= 0
            add(r3, r1), // Bottom: w + y >= 0
            sub(r3, r1), // Top:    w - y >= 0
            sub(r3, r2), // Near:   w - z >= 0 (reverse-Z near plane)
            r2,          // Far:    z >= 0 (no-op zero-normal plane for reverse-Z infinite)
        ];
        let valid = planes.iter().flatten().all(|v| v.is_finite());
        let mut plane_norms = [0.0; 6];
        if valid {
            for (dst, p) in plane_norms.iter_mut().zip(planes.iter()) {
                let norm_sq = p[0] * p[0] + p[1] * p[1] + p[2] * p[2];
                if norm_sq.is_finite() && norm_sq > 0.0 {
                    let norm = sqrt_f64(norm_sq);
                    if norm.is_finite() && norm > 0.0 {
                        *dst = norm;
                    }
                }
            }
        }
        Frustum {
            planes,
            plane_norms,
            valid,
        }
    }

    /// Returns the six clip-space frustum planes as `f32` `[a, b, c, d]` tuples
    /// (zeroed when this frustum is invalid).
    pub fn planes_f32(&self) -> [[f32; 4]; 6] {
        if !self.valid {
            return [[0.0; 4]; 6];
        }
        self.planes
            .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32])
    }

    /// Returns `true` if the world-space sphere `(center, radius)` may intersect this frustum
    /// (conservatively returns `true` when this frustum is invalid, any input is non-finite, or
    /// `radius < 0.0`). Returns `false` only when the sphere lies strictly outside at least one
    /// finite plane with a non-zero normal.
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        if !self.valid
            || !center.iter().all(|c| c.is_finite())
            || !radius.is_finite()
            || radius < 0.0
        {
            return true;
        }
        let cx = f64::from(center[0]);
        let cy = f64::from(center[1]);
        let cz = f64::from(center[2]);
        let r = f64::from(radius);
        for (p, &norm) in self.planes.iter().zip(self.plane_norms.iter()) {
            if norm <= 0.0 {
                continue;
            }
            let dist = p[0] * cx + p[1] * cy + p[2] * cz + p[3];
            if dist.is_finite() && dist < -r * norm {
                return false;
            }
        }
        true
    }

    /// Returns `true` if the world-space AABB `(min, max)` may intersect this frustum (or if any plane or
    /// AABB coordinate is non-finite / unordered, in which case culling is conservatively skipped).
    /// Returns `false` only when the AABB lies strictly outside at least one finite plane with non-zero normal.
    pub fn intersects_aabb(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        if !self.valid
            || !min.iter().all(|c| c.is_finite())
            || !max.iter().all(|c| c.is_finite())
            || min[0] > max[0]
            || min[1] > max[1]
            || min[2] > max[2]
        {
            return true;
        }
        let min = [f64::from(min[0]), f64::from(min[1]), f64::from(min[2])];
        let max = [f64::from(max[0]), f64::from(max[1]), f64::from(max[2])];
        for p in &self.planes {
            let [a, b, c, d] = *p;
            let norm_sq = a * a + b * b + c * c;
            if !norm_sq.is_finite() || norm_sq <= 0.0 {
                continue;
            }
            // Positive vertex (p-vertex): maximizes a*x + b*y + c*z + d over the AABB.
            let px = if a >= 0.0 { max[0] } else { min[0] };
            let py = if b >= 0.0 { max[1] } else { min[1] };
            let pz = if c >= 0.0 { max[2] } else { min[2] };
            let dist = a * px + b * py + c * pz + d;
            if dist.is_finite() && dist < 0.0 {
                return false;
            }
        }
        true
    }
}

/// GPU render-pass state bind counts recorded during the most recent [`SceneRenderer::encode_with`] call.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StateBindStats {
    pub pipeline_binds: usize,
    pub material_binds: usize,
    pub lighting_binds: usize,
    pub vertex_light_binds: usize,
    pub mesh_binds: usize,
}

/// What a frame's render pass has bound so far: a draw sets only what differs.
#[derive(Default)]
struct Bound {
    pipeline: Option<(Pass, bool, bool)>,
    material: Option<Option<u32>>,
    lighting: Option<Option<u32>>,
    vertex_light: Option<Option<u32>>,
    mesh: Option<u32>,
    stats: StateBindStats,
}

/// Subdirectory under the cache root holding versioned pre-decoded GPU texture/lightmap packs.
pub const TEXTURE_CACHE_SUBDIR: &str = "tex_v1";

const TEXTURE_CACHE_MAGIC: &[u8; 4] = b"OWTX";
const TEXTURE_CACHE_VERSION: u32 = 1;
/// Hard safety cap on a persisted texture pack file (512 MiB; **UNVERIFIED** host cap).
const MAX_TEXTURE_CACHE_FILE_BYTES: usize = 512 * 1024 * 1024;
const MAX_TEXTURE_CACHE_MANIFEST: usize = 4096;
const MAX_TEXTURE_CACHE_ENTRIES: usize = 16384;
const MAX_TEXTURE_CACHE_MIPS: usize = 32;
/// Staging batch budget for batched `copy_buffer_to_texture` uploads (24 MiB; **UNVERIFIED** host tuning).
const TEXTURE_STAGING_BATCH_BYTES: usize = 24 * 1024 * 1024;
/// Staging offset alignment for batched texture copies (512 B satisfies WebGPU/Vulkan/DX12/Metal block alignment).
const STAGING_OFFSET_ALIGN: usize = 512;
/// Maximum arena chunk size for merged mesh vertex/index and per-vertex light buffers (64 MiB; **UNVERIFIED**).
const MESH_ARENA_CHUNK_BYTES: u64 = 64 * 1024 * 1024;
/// Byte alignment between consecutive mesh/vertex-light slices inside an arena buffer (multiple of 4/16).
const ARENA_SLICE_ALIGN: u64 = 16;
/// Bounded LRU capacity of the per-device shared shader/layout/pipeline cache (**UNVERIFIED** host tuning).
const DEVICE_RESOURCE_CACHE_CAPACITY: usize = 2;
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

static TEX_CACHE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static SHADER_MODULE_COMPILES: AtomicUsize = AtomicUsize::new(0);
static RENDER_PIPELINE_COMPILES: AtomicUsize = AtomicUsize::new(0);

fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// Source file identity `(path, len, mtime)` recorded in a [`GpuTextureDiskCache`] manifest so any
/// modified, resized, or missing `.tfc`/package file invalidates cached packs immediately.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceFileStamp {
    pub path: String,
    pub len: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
}

impl SourceFileStamp {
    /// Captures `(path, len, mtime)` from filesystem metadata.
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("stat {}: {e}", path.display()))?;
        let modified = meta
            .modified()
            .map_err(|e| format!("mtime {}: {e}", path.display()))?;
        let since_epoch = modified
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        Ok(Self {
            path: path.to_string_lossy().into_owned(),
            len: meta.len(),
            mtime_secs: since_epoch.as_secs(),
            mtime_nanos: since_epoch.subsec_nanos(),
        })
    }

    /// Returns `true` iff the file still exists on disk with identical byte length and mtime.
    pub fn matches_disk(&self) -> bool {
        let Ok(current) = Self::from_path(Path::new(&self.path)) else {
            return false;
        };
        current.len == self.len
            && current.mtime_secs == self.mtime_secs
            && current.mtime_nanos == self.mtime_nanos
    }
}

/// Pixel format stored inside a [`CachedGpuTexture`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachedTextureFormat {
    Rgba8,
    Bc1,
    Bc3,
}

impl CachedTextureFormat {
    fn tag(self) -> u8 {
        match self {
            Self::Rgba8 => 0,
            Self::Bc1 => 1,
            Self::Bc3 => 2,
        }
    }

    fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Rgba8),
            1 => Some(Self::Bc1),
            2 => Some(Self::Bc3),
            _ => None,
        }
    }

    fn expected_mip_bytes(self, width: u32, height: u32) -> Option<usize> {
        if width == 0 || height == 0 {
            return None;
        }
        match self {
            Self::Rgba8 => (width as usize).checked_mul(height as usize)?.checked_mul(4),
            Self::Bc1 => CompressedFormat::Bc1.expected_bytes(width, height).ok(),
            Self::Bc3 => CompressedFormat::Bc3.expected_bytes(width, height).ok(),
        }
    }
}

/// One mip level inside a [`CachedGpuTexture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedTextureMip {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Pure-Rust GPU-ready pre-decoded texture/lightmap payload persisted by [`GpuTextureDiskCache`]
/// (**UNVERIFIED** host cache representation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedGpuTexture {
    pub format: CachedTextureFormat,
    pub mips: Vec<CachedTextureMip>,
    /// Optional precomputed mip-0 opacity (`Some(true)` means every pixel has alpha 255).
    pub opaque: Option<bool>,
}

impl CachedGpuTexture {
    /// Extracts the uploadable mip chain from `gpu_tex` (respecting `max_dimension` and `prefer_bc`).
    /// Returns `Some((cached, from_tfc))` when at least one valid mip fits `max_dimension`.
    pub fn from_gpu_texture(
        gpu_tex: GpuTexture,
        max_dimension: u32,
        prefer_bc: bool,
    ) -> Option<(Self, bool)> {
        match gpu_tex {
            GpuTexture::Compressed(compressed) => {
                let from_tfc = !compressed.cache_name.is_empty();
                let chain = bc_mip_chain(&compressed, max_dimension);
                if prefer_bc && !chain.is_empty() {
                    let format = match compressed.format {
                        CompressedFormat::Bc1 => CachedTextureFormat::Bc1,
                        CompressedFormat::Bc3 => CachedTextureFormat::Bc3,
                        _ => return None,
                    };
                    let mut mips = Vec::with_capacity(chain.len());
                    for idx in chain {
                        let m = &compressed.mips[idx];
                        mips.push(CachedTextureMip {
                            width: m.width,
                            height: m.height,
                            data: m.data.clone(),
                        });
                    }
                    return Some((
                        Self {
                            format,
                            mips,
                            opaque: None,
                        },
                        from_tfc,
                    ));
                }
                let rgba_asset = compressed.to_rgba().ok()?;
                Self::from_rgba_asset(rgba_asset, max_dimension).map(|c| (c, from_tfc))
            }
            GpuTexture::Rgba(asset) => {
                let from_tfc = !asset.cache_name.is_empty();
                Self::from_rgba_asset(asset, max_dimension).map(|c| (c, from_tfc))
            }
            other => {
                let rgba_asset = other.to_rgba().ok()?;
                let from_tfc = !rgba_asset.cache_name.is_empty();
                Self::from_rgba_asset(rgba_asset, max_dimension).map(|c| (c, from_tfc))
            }
        }
    }

    fn from_rgba_asset(asset: TextureAsset, max_dimension: u32) -> Option<Self> {
        let chain = mip_chain(&asset, max_dimension);
        if chain.is_empty() {
            return None;
        }
        let mut mips = Vec::with_capacity(chain.len());
        for idx in chain {
            let m = &asset.mips[idx];
            if Self::validate_rgba_len(m.width, m.height, m.rgba.len()).is_none() {
                return None;
            }
            mips.push(CachedTextureMip {
                width: m.width,
                height: m.height,
                data: m.rgba.clone(),
            });
        }
        Some(Self {
            format: CachedTextureFormat::Rgba8,
            mips,
            opaque: None,
        })
    }

    fn validate_rgba_len(width: u32, height: u32, len: usize) -> Option<()> {
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        (expected == len && width > 0 && height > 0).then_some(())
    }

    fn total_payload_bytes(&self) -> usize {
        self.mips.iter().map(|m| m.data.len()).sum()
    }
}

/// Pure-Rust versioned on-disk cache for pre-decoded map texture/lightmap packs (`OWTX` v1, stored
/// under `OPENWILLOW_CACHE_DIR/tex_v1` or `<repo_root>/local/cache/tex_v1/`).
///
/// Disabled by default under `#[cfg(test)]` unless an explicit directory is passed via
/// [`GpuTextureDiskCache::at_dir`]; validates exact `(path, len, mtime)` source manifests and an
/// FNV-1a-64 integrity checksum on every load (**UNVERIFIED** host cache format).
#[derive(Debug, Clone)]
pub struct GpuTextureDiskCache {
    dir: PathBuf,
}

impl GpuTextureDiskCache {
    /// Returns the default on-disk cache directory, or `None` in `#[cfg(test)]` or when
    /// `OPENWILLOW_CACHE_DIR` is explicitly disabled (`"0"`, `"off"`, `"disable"`).
    pub fn default_dir() -> Option<PathBuf> {
        #[cfg(test)]
        {
            None
        }
        #[cfg(not(test))]
        {
            let env_override = std::env::var_os(crate::gpu::CACHE_DIR_ENV);
            if let Some(raw) = env_override.as_deref()
                && let Some(text) = raw.to_str()
            {
                let trimmed = text.trim();
                if trimmed.eq_ignore_ascii_case("0")
                    || trimmed.eq_ignore_ascii_case("off")
                    || trimmed.eq_ignore_ascii_case("disable")
                {
                    return None;
                }
            }
            let exe = std::env::current_exe().ok();
            Some(
                crate::gpu::resolve_cache_root(env_override.as_deref(), exe.as_deref())
                    .join(TEXTURE_CACHE_SUBDIR),
            )
        }
    }

    /// Creates a cache rooted at an explicit directory (used in tests and custom callers).
    pub fn at_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Computes a deterministic 64-bit hex cache key for all texture/lightmap/shadowmap candidate
    /// paths referenced by `plan`.
    pub fn plan_pack_key(plan: &DrawPlan) -> String {
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        for slot in &plan.slots {
            for c in &slot.diffuse {
                paths.insert(c.path.as_str());
            }
            for c in &slot.normal_candidates {
                paths.insert(c.path.as_str());
            }
            for c in &slot.emissive_candidates {
                paths.insert(c.path.as_str());
            }
            for c in &slot.specular_candidates {
                paths.insert(c.path.as_str());
            }
            if let Some(sky) = &slot.sky {
                paths.insert(sky.strip.as_str());
                paths.insert(sky.clouds.as_str());
            }
        }
        for l in &plan.lightings {
            for tex in &l.textures {
                if let Some(p) = tex.as_deref() {
                    paths.insert(p);
                }
            }
            if let Some(p) = l.shadow.as_deref() {
                paths.insert(p);
            }
        }
        let mut h = FNV1A_OFFSET_BASIS;
        h = fnv1a_64_update(h, &(plan.slots.len() as u64).to_le_bytes());
        h = fnv1a_64_update(h, &(plan.lightings.len() as u64).to_le_bytes());
        for p in paths {
            h = fnv1a_64_update(h, p.as_bytes());
            h = fnv1a_64_update(h, &[0]);
        }
        format!("texpack_{h:016x}")
    }

    /// Discovers deterministic `(path, len, mtime)` stamps for the installed game's `.tfc` and
    /// `.upk` files when `OPENWILLOW_BL2` / `OW_BL2_ROOT` / `OW_GAME_DIR` / `BL2_GAME_DIR` points
    /// to a valid install directory so patching either a `.tfc` stream or an inline `.upk`
    /// texture/lightmap/shadowmap invalidates cached `.owtx` packs immediately.
    pub fn discover_install_source_stamps() -> Vec<SourceFileStamp> {
        let root = ["OPENWILLOW_BL2", "OW_BL2_ROOT", "OW_GAME_DIR", "BL2_GAME_DIR"]
            .into_iter()
            .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
            .map(PathBuf::from);
        let Some(root) = root else {
            return Vec::new();
        };
        let cooked = if root.join("WillowGame").join("CookedPCConsole").is_dir() {
            root.join("WillowGame").join("CookedPCConsole")
        } else if root.join("CookedPCConsole").is_dir() {
            root.join("CookedPCConsole")
        } else if root.is_dir() {
            root
        } else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(&cooked) else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_source = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("tfc") || e.eq_ignore_ascii_case("upk"));
            if is_source && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort();
        let mut stamps = Vec::with_capacity(paths.len());
        for path in paths {
            if let Ok(stamp) = SourceFileStamp::from_path(&path) {
                stamps.push(stamp);
            }
        }
        stamps
    }

    fn pack_path(&self, pack_key: &str) -> PathBuf {
        self.dir.join(format!("{pack_key}.owtx"))
    }

    /// Loads a validated texture/lightmap pack from disk. Returns `None` on missing file, corrupt
    /// header/body, version mismatch, checksum failure, or any stale `(path, len, mtime)` manifest
    /// entry.
    pub fn load_pack(
        &self,
        pack_key: &str,
        expected_stamps: &[SourceFileStamp],
    ) -> Option<DetMap<String, CachedGpuTexture>> {
        let path = self.pack_path(pack_key);
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() < 16 || meta.len() > MAX_TEXTURE_CACHE_FILE_BYTES as u64 {
            return None;
        }
        let raw = std::fs::read(&path).ok()?;
        if raw.len() < 16 || raw.len() > MAX_TEXTURE_CACHE_FILE_BYTES {
            return None;
        }
        if &raw[0..4] != TEXTURE_CACHE_MAGIC {
            return None;
        }
        let version = u32::from_le_bytes(raw[4..8].try_into().ok()?);
        if version != TEXTURE_CACHE_VERSION {
            return None;
        }
        let stored_checksum = u64::from_le_bytes(raw[8..16].try_into().ok()?);
        let body = &raw[16..];
        let mut calc = fnv1a_64_update(FNV1A_OFFSET_BASIS, &raw[4..8]);
        calc = fnv1a_64_update(calc, body);
        if calc != stored_checksum {
            return None;
        }

        let mut pos = 0usize;
        let read_u8 = |pos: &mut usize| -> Option<u8> {
            let b = *body.get(*pos)?;
            *pos = pos.checked_add(1)?;
            Some(b)
        };
        let read_u32 = |pos: &mut usize| -> Option<u32> {
            let end = pos.checked_add(4)?;
            let slice = body.get(*pos..end)?;
            *pos = end;
            Some(u32::from_le_bytes(slice.try_into().ok()?))
        };
        let read_u64 = |pos: &mut usize| -> Option<u64> {
            let end = pos.checked_add(8)?;
            let slice = body.get(*pos..end)?;
            *pos = end;
            Some(u64::from_le_bytes(slice.try_into().ok()?))
        };
        let read_str = |pos: &mut usize, max_len: usize| -> Option<String> {
            let len = read_u32(pos)? as usize;
            if len > max_len {
                return None;
            }
            let end = pos.checked_add(len)?;
            let bytes = body.get(*pos..end)?;
            *pos = end;
            std::str::from_utf8(bytes).ok().map(ToOwned::to_owned)
        };

        let manifest_count = read_u32(&mut pos)? as usize;
        if manifest_count == 0 || manifest_count > MAX_TEXTURE_CACHE_MANIFEST {
            return None;
        }
        let mut stored_stamps = Vec::with_capacity(manifest_count);
        for _ in 0..manifest_count {
            let stamp_path = read_str(&mut pos, 4096)?;
            let len = read_u64(&mut pos)?;
            let mtime_secs = read_u64(&mut pos)?;
            let mtime_nanos = read_u32(&mut pos)?;
            stored_stamps.push(SourceFileStamp {
                path: stamp_path,
                len,
                mtime_secs,
                mtime_nanos,
            });
        }
        if !expected_stamps.is_empty() {
            let mut sorted_expected = expected_stamps.to_vec();
            sorted_expected.sort();
            let mut sorted_stored = stored_stamps.clone();
            sorted_stored.sort();
            if sorted_expected != sorted_stored {
                return None;
            }
        }
        if !stored_stamps.iter().all(SourceFileStamp::matches_disk) {
            return None;
        }

        let entry_count = read_u32(&mut pos)? as usize;
        if entry_count > MAX_TEXTURE_CACHE_ENTRIES {
            return None;
        }
        let mut map = DetMap::new();
        for _ in 0..entry_count {
            let key = read_str(&mut pos, 2048)?;
            let fmt_tag = read_u8(&mut pos)?;
            let format = CachedTextureFormat::from_tag(fmt_tag)?;
            let opaque_tag = read_u8(&mut pos)?;
            let opaque = match opaque_tag {
                0 => None,
                1 => Some(false),
                2 => Some(true),
                _ => return None,
            };
            let mip_count = read_u32(&mut pos)? as usize;
            if mip_count == 0 || mip_count > MAX_TEXTURE_CACHE_MIPS {
                return None;
            }
            let mut mips = Vec::with_capacity(mip_count);
            for _ in 0..mip_count {
                let width = read_u32(&mut pos)?;
                let height = read_u32(&mut pos)?;
                let data_len = read_u32(&mut pos)? as usize;
                let expected_len = format.expected_mip_bytes(width, height)?;
                if data_len != expected_len {
                    return None;
                }
                let end = pos.checked_add(data_len)?;
                let data = body.get(pos..end)?.to_vec();
                pos = end;
                mips.push(CachedTextureMip {
                    width,
                    height,
                    data,
                });
            }
            map.insert(
                key,
                CachedGpuTexture {
                    format,
                    mips,
                    opaque,
                },
            );
        }
        if pos != body.len() {
            return None;
        }
        Some(map)
    }

    /// Persists `entries` alongside `stamps` atomically (temp file + rename) under `pack_key`.
    pub fn save_pack(
        &self,
        pack_key: &str,
        stamps: &[SourceFileStamp],
        entries: &DetMap<String, CachedGpuTexture>,
    ) -> Result<PathBuf, String> {
        if stamps.is_empty() {
            return Err("cannot save texture pack with empty source manifest".into());
        }
        if stamps.len() > MAX_TEXTURE_CACHE_MANIFEST {
            return Err("texture pack source manifest exceeds limit".into());
        }
        if entries.is_empty() {
            return Err("cannot save empty texture pack".into());
        }
        if entries.len() > MAX_TEXTURE_CACHE_ENTRIES {
            return Err("texture pack entry count exceeds limit".into());
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("create texture cache dir {}: {e}", self.dir.display()))?;

        let mut sorted_stamps = stamps.to_vec();
        sorted_stamps.sort();
        let mut sorted_entries: Vec<(&String, &CachedGpuTexture)> = entries.iter().collect();
        sorted_entries.sort_by(|a, b| a.0.cmp(b.0));

        let payload_est: usize = sorted_entries
            .iter()
            .map(|(k, v)| k.len() + 32 + v.total_payload_bytes())
            .sum();
        let mut out = Vec::with_capacity(64 + sorted_stamps.len() * 64 + payload_est);
        out.extend_from_slice(TEXTURE_CACHE_MAGIC);
        out.extend_from_slice(&TEXTURE_CACHE_VERSION.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes()); // checksum placeholder

        let manifest_len =
            u32::try_from(sorted_stamps.len()).map_err(|_| "manifest length overflow")?;
        out.extend_from_slice(&manifest_len.to_le_bytes());
        for s in &sorted_stamps {
            let p_bytes = s.path.as_bytes();
            let p_len = u32::try_from(p_bytes.len()).map_err(|_| "stamp path overflow")?;
            out.extend_from_slice(&p_len.to_le_bytes());
            out.extend_from_slice(p_bytes);
            out.extend_from_slice(&s.len.to_le_bytes());
            out.extend_from_slice(&s.mtime_secs.to_le_bytes());
            out.extend_from_slice(&s.mtime_nanos.to_le_bytes());
        }

        let entry_len =
            u32::try_from(sorted_entries.len()).map_err(|_| "entry count overflow")?;
        out.extend_from_slice(&entry_len.to_le_bytes());
        for (key, tex) in &sorted_entries {
            if tex.mips.is_empty() || tex.mips.len() > MAX_TEXTURE_CACHE_MIPS {
                return Err(format!("invalid mip count for cached texture {key}"));
            }
            let k_bytes = key.as_bytes();
            let k_len = u32::try_from(k_bytes.len()).map_err(|_| "texture key overflow")?;
            out.extend_from_slice(&k_len.to_le_bytes());
            out.extend_from_slice(k_bytes);
            out.push(tex.format.tag());
            out.push(match tex.opaque {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
            let mip_len = u32::try_from(tex.mips.len()).map_err(|_| "mip count overflow")?;
            out.extend_from_slice(&mip_len.to_le_bytes());
            for mip in &tex.mips {
                let expected = tex
                    .format
                    .expected_mip_bytes(mip.width, mip.height)
                    .ok_or_else(|| format!("invalid mip dimensions for {key}"))?;
                if mip.data.len() != expected {
                    return Err(format!("mip byte size mismatch for {key}"));
                }
                let d_len = u32::try_from(mip.data.len()).map_err(|_| "mip bytes overflow")?;
                out.extend_from_slice(&mip.width.to_le_bytes());
                out.extend_from_slice(&mip.height.to_le_bytes());
                out.extend_from_slice(&d_len.to_le_bytes());
                out.extend_from_slice(&mip.data);
            }
        }
        if out.len() > MAX_TEXTURE_CACHE_FILE_BYTES {
            return Err(format!(
                "texture pack of {} bytes exceeds {MAX_TEXTURE_CACHE_FILE_BYTES}-byte limit",
                out.len()
            ));
        }

        let mut calc = fnv1a_64_update(FNV1A_OFFSET_BASIS, &out[4..8]);
        calc = fnv1a_64_update(calc, &out[16..]);
        out[8..16].copy_from_slice(&calc.to_le_bytes());

        let target = self.pack_path(pack_key);
        let seq = TEX_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let tmp = self.dir.join(format!("{pack_key}.owtx.tmp.{pid}.{seq}"));
        std::fs::write(&tmp, &out).map_err(|e| format!("write texture cache temp: {e}"))?;
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("commit texture cache pack: {e}"));
        }
        Ok(target)
    }
}

/// Shared per-device GPU shader module, bind group layouts, pipeline layouts, samplers, 1x1
/// fallback textures, and compiled render pipelines so multiple `SceneRenderer` instances on the
/// same `wgpu::Device` (e.g. map transitions in persistent-window mode) compile WGSL and pipelines
/// only ONCE (**UNVERIFIED** host caching optimization).
///
/// Keyed by [`crate::gpu::Gpu::device_session_id`] (never raw `wgpu::Device::eq`, which compares
/// only `DeviceId` and can collide across separate `wgpu::Instance` hubs) and evicted automatically
/// when `Gpu` drops.
struct SharedDeviceResources {
    device: wgpu::Device,
    shader: wgpu::ShaderModule,
    globals_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    lighting_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    depth_prepass_layout: wgpu::PipelineLayout,
    shadow_globals_layout: wgpu::BindGroupLayout,
    shadow_opaque_pipeline: wgpu::RenderPipeline,
    shadow_masked_pipeline: wgpu::RenderPipeline,
    edge_apply_layout: wgpu::BindGroupLayout,
    edge_apply_pipeline: wgpu::RenderPipeline,
    height_fog_layout: wgpu::BindGroupLayout,
    height_fog_pipeline: wgpu::RenderPipeline,
    light_attenuation_layout: wgpu::BindGroupLayout,
    light_attenuation_pipeline: wgpu::RenderPipeline,
    scene_copy_layout: wgpu::BindGroupLayout,
    scene_copy_pipeline: wgpu::RenderPipeline,
    shadow_sampler: wgpu::Sampler,
    sampler: wgpu::Sampler,
    /// Shared clamp-to-edge linear sampler used by both sky strips and baked lightmap/shadow atlases.
    clamp_sampler: wgpu::Sampler,
    /// Full 3×3 `(AddressX, AddressY)` linear sampler table (`[Wrap, Clamp, Mirror] × [Wrap, Clamp, Mirror]`)
    /// so cooked `Texture2D.{AddressX, AddressY}` flags bind exact U/V addressing without heuristics.
    samplers_uv: [wgpu::Sampler; 9],
    grey: wgpu::TextureView,
    white: wgpu::TextureView,
    white_linear: wgpu::TextureView,
    black_srgb: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    default_lighting: wgpu::BindGroup,
    pipelines: Mutex<DetMap<(Pass, bool, bool), wgpu::RenderPipeline>>,
    depth_prepass_pipelines: Mutex<DetMap<(bool, bool), wgpu::RenderPipeline>>,
    sm3_dynamic_lights_pipelines: Mutex<DetMap<(bool, bool), wgpu::RenderPipeline>>,
    #[cfg(test)]
    shader_module_compiles: AtomicUsize,
    #[cfg(test)]
    render_pipeline_compiles: AtomicUsize,
}

/// Explicit RAII handle to compiled scene shaders, layouts, samplers, fallback textures, and
/// render pipelines bound to one `wgpu::Device` (for headless multi-scene callers and tests).
#[derive(Clone)]
pub struct DeviceRenderCache(Arc<SharedDeviceResources>);

impl DeviceRenderCache {
    /// Compiles the scene WGSL shader module and allocates shared layouts/samplers/fallbacks ONCE
    /// for `(device, queue)`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self(Arc::new(SharedDeviceResources::create(device, queue)))
    }

    #[cfg(test)]
    fn shader_module_compiles(&self) -> usize {
        self.0.shader_module_compiles.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    fn render_pipeline_compiles(&self) -> usize {
        self.0.render_pipeline_compiles.load(Ordering::Relaxed)
    }
}

static DEVICE_RESOURCE_CACHE: OnceLock<Mutex<Vec<(u64, Arc<SharedDeviceResources>)>>> =
    OnceLock::new();

/// Evicts the cached shared shader/pipeline resources for `session_id` (called by `Drop for Gpu`).
pub(crate) fn evict_device_resource_cache(session_id: u64) {
    if let Some(cache) = DEVICE_RESOURCE_CACHE.get() {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(id, _)| *id != session_id);
    }
}

/// Clears the process-wide shared per-device shader/pipeline resource cache.
pub fn clear_device_resource_cache() {
    if let Some(cache) = DEVICE_RESOURCE_CACHE.get() {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
    }
}

/// Total number of scene WGSL `ShaderModule` compilations performed in this process.
pub fn shader_module_compile_count() -> usize {
    SHADER_MODULE_COMPILES.load(Ordering::Relaxed)
}

/// Total number of scene `RenderPipeline` compilations performed in this process.
pub fn render_pipeline_compile_count() -> usize {
    RENDER_PIPELINE_COMPILES.load(Ordering::Relaxed)
}

impl SharedDeviceResources {
    fn get_or_create_for_session(
        session_id: u64,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Arc<Self> {
        let cache = DEVICE_RESOURCE_CACHE.get_or_init(|| Mutex::new(Vec::new()));
        {
            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = guard
                .iter()
                .position(|(id, entry)| *id == session_id && entry.device == *device)
            {
                let (id, entry) = guard.remove(pos);
                let out = Arc::clone(&entry);
                guard.push((id, entry));
                return out;
            }
        }
        let created = Arc::new(Self::create(device, queue));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard
            .iter()
            .position(|(id, entry)| *id == session_id && entry.device == *device)
        {
            let (id, entry) = guard.remove(pos);
            let out = Arc::clone(&entry);
            guard.push((id, entry));
            return out;
        }
        guard.push((session_id, Arc::clone(&created)));
        while guard.len() > DEVICE_RESOURCE_CACHE_CAPACITY {
            guard.remove(0);
        }
        created
    }

    fn create(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        #[cfg(test)]
        let mut shader_compiles = 0usize;
        SHADER_MODULE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        {
            shader_compiles += 1;
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform(1, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let shadow_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("directional shadow globals"),
                entries: &[uniform(0, wgpu::ShaderStages::VERTEX)],
            });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                uniform(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(5),
                texture_entry(6),
                texture_entry(7),
            ],
        });
        let lighting_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lighting"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&material_layout),
                Some(&lighting_layout),
            ],
            immediate_size: 0,
        });
        let depth_prepass_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("scene depth prepass"),
                bind_group_layouts: &[Some(&globals_layout)],
                immediate_size: 0,
            });
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("directional shadow shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_SHADER.into()),
        });
        let shadow_opaque_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("directional shadow opaque"),
                bind_group_layouts: &[Some(&shadow_globals_layout)],
                immediate_size: 0,
            });
        let shadow_masked_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("directional shadow masked"),
                bind_group_layouts: &[Some(&shadow_globals_layout), Some(&material_layout)],
                immediate_size: 0,
            });
        let shadow_bias_state = wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 1.75,
            clamp: 0.0,
        };
        let shadow_opaque_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("directional shadow opaque"),
                layout: Some(&shadow_opaque_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some("vs_shadow_opaque"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                            ],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: shadow_bias_state,
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            });
        let shadow_masked_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("directional shadow masked"),
                layout: Some(&shadow_masked_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some("vs_shadow_masked"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &[
                                wgpu::VertexAttribute {
                                    format: wgpu::VertexFormat::Float32x3,
                                    offset: 0,
                                    shader_location: 0,
                                },
                                wgpu::VertexAttribute {
                                    format: wgpu::VertexFormat::Float32x2,
                                    offset: 24,
                                    shader_location: 2,
                                },
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                            ],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: shadow_bias_state,
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shadow_shader,
                    entry_point: Some("fs_shadow_masked"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("directional shadow pcf"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let depth_fullscreen_layout = |label: &str| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    uniform(1, wgpu::ShaderStages::FRAGMENT),
                ],
            })
        };
        let edge_apply_layout = depth_fullscreen_layout("pre-fog edge apply");
        let edge_apply_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pre-fog edge apply"),
            bind_group_layouts: &[Some(&edge_apply_layout)],
            immediate_size: 0,
        });
        let edge_apply_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pre-fog edge apply shader"),
            source: wgpu::ShaderSource::Wgsl(EDGE_APPLY_SHADER.into()),
        });
        let edge_apply_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pre-fog edge apply"),
            layout: Some(&edge_apply_pl),
            vertex: wgpu::VertexState {
                module: &edge_apply_shader,
                entry_point: Some("vs_edge_apply"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &edge_apply_shader,
                entry_point: Some("fs_edge_apply"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    // Exact BL2 EdgeApply multiplicative blend: Dst.rgb = Src.rgb * Dst.rgb, Dst.a = Dst.a.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::Src,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let height_fog_layout = depth_fullscreen_layout("fullscreen height fog");
        let height_fog_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fullscreen height fog"),
            bind_group_layouts: &[Some(&height_fog_layout)],
            immediate_size: 0,
        });
        let height_fog_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fullscreen height fog shader"),
            source: wgpu::ShaderSource::Wgsl(HEIGHT_FOG_SHADER.into()),
        });
        let height_fog_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fullscreen height fog"),
            layout: Some(&height_fog_pl),
            vertex: wgpu::VertexState {
                module: &height_fog_shader,
                entry_point: Some("vs_height_fog"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &height_fog_shader,
                entry_point: Some("fs_height_fog"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    // Exact UE3 HeightFog blend: Dst.rgb = Src.rgb (inscatter) + Dst.rgb * Src.a (T_total).
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::SrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let light_attenuation_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("screen-space light attenuation"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                    uniform(3, wgpu::ShaderStages::FRAGMENT),
                ],
            });
        let light_attenuation_pl =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("screen-space light attenuation"),
                bind_group_layouts: &[Some(&light_attenuation_layout)],
                immediate_size: 0,
            });
        let light_attenuation_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen-space light attenuation shader"),
            source: wgpu::ShaderSource::Wgsl(LIGHT_ATTENUATION_SHADER.into()),
        });
        let light_attenuation_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("screen-space light attenuation"),
                layout: Some(&light_attenuation_pl),
                vertex: wgpu::VertexState {
                    module: &light_attenuation_shader,
                    entry_point: Some("vs_light_attenuation"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &light_attenuation_shader,
                    entry_point: Some("fs_light_attenuation"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let scene_copy_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("scene color/depth copy"),
                entries: &[
                    texture_entry(0),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    uniform(2, wgpu::ShaderStages::FRAGMENT),
                ],
            });
        let scene_copy_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene color/depth copy"),
            bind_group_layouts: &[Some(&scene_copy_layout)],
            immediate_size: 0,
        });
        let scene_copy_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene color/depth copy shader"),
            source: wgpu::ShaderSource::Wgsl(SCENE_COPY_SHADER.into()),
        });
        let scene_copy_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene color/depth copy"),
            layout: Some(&scene_copy_pl),
            vertex: wgpu::VertexState {
                module: &scene_copy_shader,
                entry_point: Some("vs_scene_copy"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &scene_copy_shader,
                entry_point: Some("fs_scene_copy"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clamp linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let make_uv_sampler = |u: wgpu::AddressMode, v: wgpu::AddressMode| {
            let aniso: u16 = if u == wgpu::AddressMode::Repeat && v == wgpu::AddressMode::Repeat { 8 } else { 1 };
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sm3 uv address sampler"),
                address_mode_u: u,
                address_mode_v: v,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: aniso,
                ..Default::default()
            })
        };
        let samplers_uv = [
            sampler.clone(),
            make_uv_sampler(wgpu::AddressMode::Repeat, wgpu::AddressMode::ClampToEdge),
            make_uv_sampler(wgpu::AddressMode::Repeat, wgpu::AddressMode::MirrorRepeat),
            make_uv_sampler(wgpu::AddressMode::ClampToEdge, wgpu::AddressMode::Repeat),
            clamp_sampler.clone(),
            make_uv_sampler(
                wgpu::AddressMode::ClampToEdge,
                wgpu::AddressMode::MirrorRepeat,
            ),
            make_uv_sampler(wgpu::AddressMode::MirrorRepeat, wgpu::AddressMode::Repeat),
            make_uv_sampler(
                wgpu::AddressMode::MirrorRepeat,
                wgpu::AddressMode::ClampToEdge,
            ),
            make_uv_sampler(
                wgpu::AddressMode::MirrorRepeat,
                wgpu::AddressMode::MirrorRepeat,
            ),
        ];
        // Share deduplicated 1x1 fallback textures per device (`white_linear` serves both specular
        // neutral fallback and fully-lit shadow fallback).
        let grey =
            upload_rgba(device, queue, &[(1, 1, &GREY[..])], true).create_view(&Default::default());
        let white = upload_rgba(device, queue, &[(1, 1, &[255, 255, 255, 255][..])], true)
            .create_view(&Default::default());
        let white_linear = upload_rgba(device, queue, &[(1, 1, &[255, 255, 255, 255][..])], false)
            .create_view(&Default::default());
        let black_srgb = upload_rgba(device, queue, &[(1, 1, &[0, 0, 0, 255][..])], true)
            .create_view(&Default::default());
        let black_linear = upload_rgba(device, queue, &[(1, 1, &[0, 0, 0, 255][..])], false)
            .create_view(&Default::default());
        let flat_normal = upload_rgba(device, queue, &[(1, 1, &FLAT_NORMAL[..])], false)
            .create_view(&Default::default());
        let default_lighting = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lighting"),
            layout: &lighting_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&black_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&black_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&white_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&clamp_sampler),
                },
            ],
        });
        Self {
            device: device.clone(),
            shader,
            globals_layout,
            material_layout,
            lighting_layout,
            layout,
            depth_prepass_layout,
            shadow_globals_layout,
            shadow_opaque_pipeline,
            shadow_masked_pipeline,
            edge_apply_layout,
            edge_apply_pipeline,
            height_fog_layout,
            height_fog_pipeline,
            light_attenuation_layout,
            light_attenuation_pipeline,
            scene_copy_layout,
            scene_copy_pipeline,
            shadow_sampler,
            sampler,
            clamp_sampler,
            samplers_uv,
            grey,
            white,
            white_linear,
            black_srgb,
            flat_normal,
            default_lighting,
            pipelines: Mutex::new(DetMap::new()),
            depth_prepass_pipelines: Mutex::new(DetMap::new()),
            sm3_dynamic_lights_pipelines: Mutex::new(DetMap::new()),
            #[cfg(test)]
            shader_module_compiles: AtomicUsize::new(shader_compiles),
            #[cfg(test)]
            render_pipeline_compiles: AtomicUsize::new(0),
        }
    }

    fn get_sm3_dynamic_lights_pipeline(
        &self,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        let key = (two_sided, mirrored);
        {
            let guard = self
                .sm3_dynamic_lights_pipelines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(p) = guard.get(&key) {
                return p.clone();
            }
        }
        let front_face = if mirrored {
            MIRRORED_FRONT_FACE
        } else {
            FRONT_FACE
        };
        let cull_mode = (!two_sided).then_some(wgpu::Face::Back);
        let built = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sm3 additive dynamic lights"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![
                                0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                                7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                                11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_LIGHT_BYTES,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_sm3_dynamic_lights"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent::OVER,
                        }),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let mut guard = self
            .sm3_dynamic_lights_pipelines
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.entry(key).or_insert_with(|| built.clone()).clone()
    }

    fn build_depth_prepass_pipeline(&self, two_sided: bool, mirrored: bool) -> wgpu::RenderPipeline {
        RENDER_PIPELINE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        self.render_pipeline_compiles.fetch_add(1, Ordering::Relaxed);
        self.build_depth_prepass_pipeline_with_module(&self.device, &self.shader, two_sided, mirrored)
    }

    fn build_depth_prepass_pipeline_with_module(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        let front_face = if mirrored {
            MIRRORED_FRONT_FACE
        } else {
            FRONT_FACE
        };
        let cull_mode = (!two_sided).then_some(wgpu::Face::Back);
        device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene depth prepass"),
                layout: Some(&self.depth_prepass_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_depth_prepass"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                            ],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
    }

    fn build_scene_pipeline(
        &self,
        pass: Pass,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        RENDER_PIPELINE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        self.render_pipeline_compiles.fetch_add(1, Ordering::Relaxed);
        self.build_scene_pipeline_with_module(&self.device, &self.shader, pass, two_sided, mirrored)
    }

    fn build_scene_pipeline_with_module(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        pass: Pass,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        let front_face = if mirrored {
            MIRRORED_FRONT_FACE
        } else {
            FRONT_FACE
        };
        let cull_mode = (!two_sided && pass != Pass::Sky).then_some(wgpu::Face::Back);
        let blend = match pass {
            Pass::Sky | Pass::Opaque | Pass::Masked => wgpu::BlendState::REPLACE,
            Pass::Translucent => wgpu::BlendState::ALPHA_BLENDING,
            Pass::Additive => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            Pass::Modulate => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Dst,
                    dst_factor: wgpu::BlendFactor::Zero,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
        };
        let (write, compare) = match pass {
            Pass::Opaque => (false, wgpu::CompareFunction::Equal),
            Pass::Masked => (true, wgpu::CompareFunction::GreaterEqual),
            Pass::Sky => (false, wgpu::CompareFunction::Always),
            _ => (false, wgpu::CompareFunction::GreaterEqual),
        };
        device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![
                                0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                                7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                                11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_LIGHT_BYTES,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
    }
}

/// Byte sub-range within one merged GPU arena buffer.
#[derive(Clone)]
struct ArenaSlice {
    arena: usize,
    range: std::ops::Range<u64>,
}

struct GpuMesh {
    vertices: ArenaSlice,
    indices: ArenaSlice,
}

/// One pending texture queued for parallel CPU staging and batched single-submit GPU upload.
struct PendingTextureUpload {
    tex_id: usize,
    tex: CachedGpuTexture,
    srgb: bool,
    luma_as_alpha: bool,
    need_alpha_check: bool,
}

struct StagedMipCopy {
    mip_level: u32,
    rel_offset: usize,
    bytes_per_row: u32,
    rows_per_image: u32,
    copy_width: u32,
    copy_height: u32,
}

struct StagedTexture {
    tex_id: usize,
    width: u32,
    height: u32,
    mip_level_count: u32,
    format: wgpu::TextureFormat,
    opaque: bool,
    raw_upload_bytes: u64,
    staged_bytes: Vec<u8>,
    mip_copies: Vec<StagedMipCopy>,
}

fn align_up_usize(value: usize, align: usize) -> usize {
    debug_assert!(align > 0 && align.is_power_of_two());
    (value + align - 1) & !(align - 1)
}

fn stage_one_texture(job: PendingTextureUpload, supports_bc: bool) -> Option<StagedTexture> {
    let PendingTextureUpload {
        tex_id,
        tex,
        srgb,
        luma_as_alpha,
        need_alpha_check,
    } = job;
    let first = tex.mips.first()?;
    let (base_w, base_h) = (first.width, first.height);
    let can_bc = supports_bc
        && !luma_as_alpha
        && matches!(tex.format, CachedTextureFormat::Bc1 | CachedTextureFormat::Bc3)
        && base_w >= 4
        && base_h >= 4
        && base_w % 4 == 0
        && base_h % 4 == 0;
    let align_bpr = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;

    if can_bc {
        let cf = match tex.format {
            CachedTextureFormat::Bc1 => CompressedFormat::Bc1,
            CachedTextureFormat::Bc3 => CompressedFormat::Bc3,
            CachedTextureFormat::Rgba8 => return None,
        };
        let wgpu_format = wgpu_bc_format(cf, srgb)?;
        let block_bytes = cf.block_bytes();
        let opaque = if !need_alpha_check {
            false
        } else if let Some(cached_opaque) = tex.opaque {
            cached_opaque
        } else {
            cf.has_alpha_below_255(&first.data, first.width, first.height)
                .is_ok_and(|has| !has)
        };
        let mut raw_upload_bytes = 0u64;
        let mut total_staged = 0usize;
        for mip in &tex.mips {
            if mip.width == 0 || mip.height == 0 {
                return None;
            }
            let expected = cf.expected_bytes(mip.width, mip.height).ok()?;
            if mip.data.len() != expected {
                return None;
            }
            raw_upload_bytes += mip.data.len() as u64;
            let blocks_x = mip.width.div_ceil(4) as usize;
            let blocks_y = mip.height.div_ceil(4) as usize;
            let padded_bpr = align_up_usize(blocks_x * block_bytes, align_bpr);
            total_staged = align_up_usize(total_staged, STAGING_OFFSET_ALIGN) + padded_bpr * blocks_y;
        }
        let mut staged_bytes = Vec::with_capacity(total_staged);
        let mut mip_copies = Vec::with_capacity(tex.mips.len());
        for (level, mip) in tex.mips.iter().enumerate() {
            let aligned_off = align_up_usize(staged_bytes.len(), STAGING_OFFSET_ALIGN);
            staged_bytes.resize(aligned_off, 0u8);
            let blocks_x = mip.width.div_ceil(4) as usize;
            let blocks_y = mip.height.div_ceil(4) as usize;
            let unpadded_bpr = blocks_x * block_bytes;
            let padded_bpr = align_up_usize(unpadded_bpr, align_bpr);
            if unpadded_bpr == padded_bpr {
                staged_bytes.extend_from_slice(&mip.data);
            } else {
                let row_pad = padded_bpr - unpadded_bpr;
                for row in 0..blocks_y {
                    let src_start = row * unpadded_bpr;
                    staged_bytes.extend_from_slice(&mip.data[src_start..src_start + unpadded_bpr]);
                    staged_bytes.resize(staged_bytes.len() + row_pad, 0u8);
                }
            }
            mip_copies.push(StagedMipCopy {
                mip_level: u32::try_from(level).ok()?,
                rel_offset: aligned_off,
                bytes_per_row: u32::try_from(padded_bpr).ok()?,
                rows_per_image: u32::try_from(blocks_y).ok()?,
                copy_width: (blocks_x as u32) * 4,
                copy_height: (blocks_y as u32) * 4,
            });
        }
        return Some(StagedTexture {
            tex_id,
            width: base_w,
            height: base_h,
            mip_level_count: u32::try_from(tex.mips.len()).ok()?,
            format: wgpu_format,
            opaque,
            raw_upload_bytes,
            staged_bytes,
            mip_copies,
        });
    }

    // RGBA8 path (native RGBA8, non-BC GPU fallback decode from BC1/BC3, or `luma_as_alpha`).
    let mut rgba_mips: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(tex.mips.len());
    for mip in tex.mips {
        if mip.width == 0 || mip.height == 0 {
            return None;
        }
        let mut rgba = match tex.format {
            CachedTextureFormat::Rgba8 => {
                CachedGpuTexture::validate_rgba_len(mip.width, mip.height, mip.data.len())?;
                mip.data
            }
            CachedTextureFormat::Bc1 => {
                CompressedFormat::Bc1.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
            CachedTextureFormat::Bc3 => {
                CompressedFormat::Bc3.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
        };
        if luma_as_alpha {
            for px in rgba.chunks_exact_mut(4) {
                let peak = px[0].max(px[1]).max(px[2]);
                let soft_a = (f32::from(peak) * 0.65).round().clamp(0.0, 255.0) as u8;
                px[0] = 255;
                px[1] = 255;
                px[2] = 255;
                px[3] = soft_a;
            }
        }
        rgba_mips.push((mip.width, mip.height, rgba));
    }
    let opaque = if luma_as_alpha || !need_alpha_check {
        false
    } else if let Some(cached_opaque) = tex.opaque {
        cached_opaque
    } else {
        rgba_mips
            .first()
            .is_some_and(|(_, _, rgba)| rgba.chunks_exact(4).all(|p| p[3] == 255))
    };
    let mut raw_upload_bytes = 0u64;
    let mut total_staged = 0usize;
    for (w, h, rgba) in &rgba_mips {
        raw_upload_bytes += rgba.len() as u64;
        let padded_bpr = align_up_usize((*w as usize) * 4, align_bpr);
        total_staged = align_up_usize(total_staged, STAGING_OFFSET_ALIGN) + padded_bpr * (*h as usize);
    }
    let mut staged_bytes = Vec::with_capacity(total_staged);
    let mut mip_copies = Vec::with_capacity(rgba_mips.len());
    for (level, (w, h, rgba)) in rgba_mips.into_iter().enumerate() {
        let aligned_off = align_up_usize(staged_bytes.len(), STAGING_OFFSET_ALIGN);
        staged_bytes.resize(aligned_off, 0u8);
        let unpadded_bpr = (w as usize) * 4;
        let padded_bpr = align_up_usize(unpadded_bpr, align_bpr);
        if unpadded_bpr == padded_bpr {
            staged_bytes.extend_from_slice(&rgba);
        } else {
            let row_pad = padded_bpr - unpadded_bpr;
            for row in 0..(h as usize) {
                let src_start = row * unpadded_bpr;
                staged_bytes.extend_from_slice(&rgba[src_start..src_start + unpadded_bpr]);
                staged_bytes.resize(staged_bytes.len() + row_pad, 0u8);
            }
        }
        mip_copies.push(StagedMipCopy {
            mip_level: u32::try_from(level).ok()?,
            rel_offset: aligned_off,
            bytes_per_row: u32::try_from(padded_bpr).ok()?,
            rows_per_image: h,
            copy_width: w,
            copy_height: h,
        });
    }
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    Some(StagedTexture {
        tex_id,
        width: base_w,
        height: base_h,
        mip_level_count: u32::try_from(mip_copies.len()).ok()?,
        format,
        opaque,
        raw_upload_bytes,
        staged_bytes,
        mip_copies,
    })
}

/// Stages a batch of pending textures across CPU cores in parallel (`std::thread::scope`) and
/// uploads them via batched `copy_buffer_to_texture` staging chunks (1 staging buffer + 1 command
/// encoder submit per chunk instead of 1 staging buffer per mip level).
fn flush_texture_batch(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    supports_bc: bool,
    max_buffer: u64,
    pending: &mut Vec<PendingTextureUpload>,
    finished_views: &mut [Option<(wgpu::TextureView, bool)>],
    upload: &mut UploadStats,
) {
    if pending.is_empty() {
        return;
    }
    let batch = std::mem::take(pending);
    let staged_list: Vec<Option<StagedTexture>> = if batch.len() >= 2 {
        let worker_count = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4)
            .clamp(1, 8)
            .min(batch.len());
        let mut results: Vec<Option<StagedTexture>> = (0..batch.len()).map(|_| None).collect();
        let chunk_size = batch.len().div_ceil(worker_count);
        let mut jobs_iter = batch.into_iter();
        let mut job_chunks: Vec<Vec<PendingTextureUpload>> = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let chunk: Vec<_> = jobs_iter.by_ref().take(chunk_size).collect();
            if !chunk.is_empty() {
                job_chunks.push(chunk);
            }
        }
        std::thread::scope(|scope| {
            let mut rest = results.as_mut_slice();
            for chunk in job_chunks {
                let (out_slice, tail) = rest.split_at_mut(chunk.len());
                rest = tail;
                scope.spawn(move || {
                    for (slot, job) in out_slice.iter_mut().zip(chunk.into_iter()) {
                        *slot = stage_one_texture(job, supports_bc);
                    }
                });
            }
        });
        results
    } else {
        batch
            .into_iter()
            .map(|job| stage_one_texture(job, supports_bc))
            .collect()
    };

    let staged_ok: Vec<StagedTexture> = staged_list.into_iter().flatten().collect();
    if staged_ok.is_empty() {
        return;
    }

    let chunk_limit = max_buffer.min(TEXTURE_STAGING_BATCH_BYTES as u64) as usize;
    let mut idx = 0usize;
    while idx < staged_ok.len() {
        // Group consecutive staged textures whose combined aligned bytes fit inside `chunk_limit`.
        let start = idx;
        let mut total_bytes = 0usize;
        let mut offsets = Vec::new();
        while idx < staged_ok.len() {
            let item = &staged_ok[idx];
            let aligned_base = align_up_usize(total_bytes, STAGING_OFFSET_ALIGN);
            let next_total = aligned_base.saturating_add(item.staged_bytes.len());
            if !offsets.is_empty() && next_total > chunk_limit {
                break;
            }
            if offsets.is_empty() && (next_total as u64) > max_buffer {
                // Single texture exceeds max_buffer_size; fall back cleanly to queue.write_texture per mip.
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("scene texture"),
                    size: wgpu::Extent3d {
                        width: item.width,
                        height: item.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: item.mip_level_count,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: item.format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                for mc in &item.mip_copies {
                    let mip_bytes = (mc.bytes_per_row as usize) * (mc.rows_per_image as usize);
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &texture,
                            mip_level: mc.mip_level,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &item.staged_bytes[mc.rel_offset..mc.rel_offset + mip_bytes],
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(mc.bytes_per_row),
                            rows_per_image: Some(mc.rows_per_image),
                        },
                        wgpu::Extent3d {
                            width: mc.copy_width,
                            height: mc.copy_height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                upload.texture_bytes += item.raw_upload_bytes;
                upload.textures += 1;
                finished_views[item.tex_id] =
                    Some((texture.create_view(&Default::default()), item.opaque));
                idx += 1;
                break;
            }
            offsets.push(aligned_base);
            total_bytes = next_total;
            idx += 1;
        }
        if offsets.is_empty() {
            continue;
        }
        let buf_size = align_up_usize(total_bytes.max(4), wgpu::COPY_BUFFER_ALIGNMENT as usize) as u64;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("texture upload staging"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        {
            let mut mapped = staging
                .get_mapped_range_mut(..)
                .expect("mapped staging buffer");
            for (item, &base) in staged_ok[start..start + offsets.len()].iter().zip(&offsets) {
                mapped
                    .slice(base..base + item.staged_bytes.len())
                    .copy_from_slice(&item.staged_bytes);
            }
        }
        staging.unmap();

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("batched texture upload"),
        });
        for (item, &base) in staged_ok[start..start + offsets.len()].iter().zip(&offsets) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("scene texture"),
                size: wgpu::Extent3d {
                    width: item.width,
                    height: item.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: item.mip_level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: item.format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for mc in &item.mip_copies {
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: (base + mc.rel_offset) as u64,
                            bytes_per_row: Some(mc.bytes_per_row),
                            rows_per_image: Some(mc.rows_per_image),
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: mc.mip_level,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: mc.copy_width,
                        height: mc.copy_height,
                        depth_or_array_layers: 1,
                    },
                );
            }
            upload.texture_bytes += item.raw_upload_bytes;
            upload.textures += 1;
            finished_views[item.tex_id] =
                Some((texture.create_view(&Default::default()), item.opaque));
        }
        queue.submit([encoder.finish()]);
    }
}

/// Decodes and uploads a cooked UE3 `Engine.TextureCube` from its 6 face `Texture2D` paths
/// (`[+X, -X, +Y, -Y, +Z, -Z]`) into a real `wgpu::TextureViewDimension::Cube` GPU texture (with
/// mipmaps when present, bounded to `max_dimension.min(512)` per face). Returns `None` cleanly
/// if any face is missing or fails validation so callers fall back to `FallbackCube`.
fn upload_cube_texture<F>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    faces: &[String; 6],
    srgb: bool,
    max_dimension: u32,
    supports_bc: bool,
    textures: &mut F,
) -> Option<wgpu::TextureView>
where
    F: FnMut(&str) -> Result<GpuTexture, String> + ?Sized,
{
    let cube_max_dim = max_dimension.min(512).max(1);
    let mut cached_faces: Vec<CachedGpuTexture> = Vec::with_capacity(6);
    for face_path in faces {
        let gpu_tex = textures(face_path).ok()?;
        let (cached, _) = CachedGpuTexture::from_gpu_texture(gpu_tex, cube_max_dim, supports_bc)?;
        if cached.mips.is_empty() {
            return None;
        }
        cached_faces.push(cached);
    }
    upload_cached_cube_texture(device, queue, &cached_faces, srgb, cube_max_dim, supports_bc)
}

fn upload_cached_cube_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cached_faces: &[CachedGpuTexture],
    srgb: bool,
    cube_max_dim: u32,
    supports_bc: bool,
) -> Option<wgpu::TextureView> {
    if cached_faces.len() != 6 || cached_faces.iter().any(|f| f.mips.is_empty()) {
        return None;
    }

    let first_fmt = cached_faces[0].format;
    let first_w = cached_faces[0].mips[0].width;
    let first_h = cached_faces[0].mips[0].height;
    let uniform_square = first_w > 0
        && first_w == first_h
        && cached_faces.iter().all(|f| {
            f.format == first_fmt
                && f.mips[0].width == first_w
                && f.mips[0].height == first_h
        });
    if !uniform_square {
        return None;
    }

    let bc_fast_path = supports_bc
        && matches!(first_fmt, CachedTextureFormat::Bc1 | CachedTextureFormat::Bc3)
        && first_w % 4 == 0
        && first_h % 4 == 0;

    if bc_fast_path {
        let block_bytes = match first_fmt {
            CachedTextureFormat::Bc1 => 8usize,
            CachedTextureFormat::Bc3 => 16usize,
            CachedTextureFormat::Rgba8 => unreachable!(),
        };
        let min_mips = cached_faces.iter().map(|f| f.mips.len()).min().unwrap_or(1);
        let mut usable_mips = 0usize;
        let mut expected_w = first_w;
        let mut expected_h = first_h;
        for m in 0..min_mips {
            let mw = cached_faces[0].mips[m].width;
            let mh = cached_faces[0].mips[m].height;
            if mw != expected_w || mh != expected_h || mw < 4 || mh < 4 || mw != mh || mw % 4 != 0 {
                break;
            }
            let expected_len = ((mw as usize) / 4) * ((mh as usize) / 4) * block_bytes;
            if cached_faces
                .iter()
                .all(|f| f.mips[m].width == mw && f.mips[m].height == mh && f.mips[m].data.len() == expected_len)
            {
                usable_mips += 1;
                expected_w = (mw / 2).max(1);
                expected_h = (mh / 2).max(1);
            } else {
                break;
            }
        }
        if usable_mips > 0 {
            let wgpu_fmt = match (first_fmt, srgb) {
                (CachedTextureFormat::Bc1, true) => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
                (CachedTextureFormat::Bc1, false) => wgpu::TextureFormat::Bc1RgbaUnorm,
                (CachedTextureFormat::Bc3, true) => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
                (CachedTextureFormat::Bc3, false) => wgpu::TextureFormat::Bc3RgbaUnorm,
                (CachedTextureFormat::Rgba8, _) => unreachable!(),
            };
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sm3 cooked cube (bc)"),
                size: wgpu::Extent3d {
                    width: first_w,
                    height: first_h,
                    depth_or_array_layers: 6,
                },
                mip_level_count: usable_mips as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu_fmt,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for (layer, face) in cached_faces.iter().enumerate() {
                for (mip_idx, mip) in face.mips.iter().take(usable_mips).enumerate() {
                    let blocks_x = (mip.width as usize) / 4;
                    let blocks_y = (mip.height as usize) / 4;
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &tex,
                            mip_level: mip_idx as u32,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: layer as u32,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        &mip.data,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some((blocks_x * block_bytes) as u32),
                            rows_per_image: Some(blocks_y as u32),
                        },
                        wgpu::Extent3d {
                            width: mip.width,
                            height: mip.height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
            let view = tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            });
            if crate::executor::block_on(scope.pop()).is_none() {
                return Some(view);
            }
        }
    }

    // RGBA8 fallback path (handles non-BC adapters, RGBA8 cooked cubes, or non-4-aligned square faces).
    // `uniform_square` was enforced above, so faces are never silently resampled.
    let decode_face_mip_rgba = |face: &CachedGpuTexture, mip_idx: usize| -> Option<(u32, u32, Vec<u8>)> {
        let mip = face.mips.get(mip_idx)?;
        let rgba = match face.format {
            CachedTextureFormat::Rgba8 => {
                CachedGpuTexture::validate_rgba_len(mip.width, mip.height, mip.data.len())?;
                mip.data.clone()
            }
            CachedTextureFormat::Bc1 => {
                CompressedFormat::Bc1.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
            CachedTextureFormat::Bc3 => {
                CompressedFormat::Bc3.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
        };
        Some((mip.width, mip.height, rgba))
    };

    let side = first_w;
    if side == 0 || side > cube_max_dim {
        return None;
    }

    let mut rgba_faces: Vec<Vec<u8>> = Vec::with_capacity(6);
    for face in cached_faces {
        let (fw, fh, rgba) = decode_face_mip_rgba(face, 0)?;
        if fw != side || fh != side {
            return None;
        }
        rgba_faces.push(rgba);
    }

    let wgpu_fmt = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sm3 cooked cube (rgba8)"),
        size: wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu_fmt,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, pixels) in rgba_faces.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer as u32,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 4),
                rows_per_image: Some(side),
            },
            wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
        );
    }
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    });
    if crate::executor::block_on(scope.pop()).is_none() {
        Some(view)
    } else {
        None
    }
}

struct ArenaPlacement {
    item_idx: usize,
    offset: usize,
    len: usize,
}

struct ArenaChunkPlan {
    total_bytes: usize,
    placements: Vec<ArenaPlacement>,
}

/// Plans deterministic 16-byte-aligned byte slices across one or more arena chunks bounded by
/// `chunk_limit` (always `<= max_buffer`).
fn plan_arena_chunks(
    lengths: &[usize],
    chunk_limit: u64,
) -> (Vec<ArenaChunkPlan>, Vec<ArenaSlice>) {
    let limit = usize::try_from(chunk_limit).unwrap_or(usize::MAX).max(16);
    let mut chunks: Vec<ArenaChunkPlan> = Vec::new();
    let mut slices: Vec<ArenaSlice> = Vec::with_capacity(lengths.len());
    for (item_idx, &len) in lengths.iter().enumerate() {
        if len == 0 {
            slices.push(ArenaSlice {
                arena: 0,
                range: 0..0,
            });
            continue;
        }
        let need_new = match chunks.last() {
            None => true,
            Some(last) => {
                let off = align_up_usize(last.total_bytes, ARENA_SLICE_ALIGN as usize);
                off.saturating_add(len) > limit
            }
        };
        if need_new {
            chunks.push(ArenaChunkPlan {
                total_bytes: 0,
                placements: Vec::new(),
            });
        }
        let arena_idx = chunks.len() - 1;
        let chunk = chunks.last_mut().expect("chunk exists");
        let off = align_up_usize(chunk.total_bytes, ARENA_SLICE_ALIGN as usize);
        chunk.placements.push(ArenaPlacement {
            item_idx,
            offset: off,
            len,
        });
        chunk.total_bytes = off + len;
        slices.push(ArenaSlice {
            arena: arena_idx,
            range: (off as u64)..((off + len) as u64),
        });
    }
    (chunks, slices)
}

/// Packs one [`ArenaChunkPlan`] in parallel across disjoint mutable sub-slices using
/// `std::thread::scope` (zero `unsafe`, zero intermediate `Vec<u8>` allocations, deterministic
/// byte output).
fn pack_arena_chunk_parallel<F>(plan: &ArenaChunkPlan, pack_item: F) -> Vec<u8>
where
    F: Fn(usize, &mut [u8]) + Sync,
{
    let mut buf = vec![0u8; plan.total_bytes];
    if plan.placements.is_empty() {
        return buf;
    }
    let worker_count = if plan.placements.len() >= 8 && plan.total_bytes >= 64 * 1024 {
        std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4)
            .clamp(1, 8)
            .min(plan.placements.len())
    } else {
        usize::from(true)
    };
    if worker_count <= 1 {
        for p in &plan.placements {
            pack_item(p.item_idx, &mut buf[p.offset..p.offset + p.len]);
        }
        return buf;
    }
    let chunk_items = plan.placements.len().div_ceil(worker_count);
    let mut remaining = buf.as_mut_slice();
    let mut base_offset = 0usize;
    let mut tasks: Vec<(usize, &mut [u8], &[ArenaPlacement])> = Vec::with_capacity(worker_count);
    for group in plan.placements.chunks(chunk_items) {
        let group_end = group.last().map_or(base_offset, |p| p.offset + p.len);
        let take = group_end - base_offset;
        let (head, tail) = remaining.split_at_mut(take);
        tasks.push((base_offset, head, group));
        remaining = tail;
        base_offset = group_end;
    }
    std::thread::scope(|scope| {
        let pack_ref = &pack_item;
        for (slice_base, slice, group) in tasks {
            scope.spawn(move || {
                for p in group {
                    let rel = p.offset - slice_base;
                    pack_ref(p.item_idx, &mut slice[rel..rel + p.len]);
                }
            });
        }
    });
    buf
}

struct GpuBatch {
    key: BatchKey,
    pass: Pass,
    is_decal: bool,
    first_index: u32,
    index_count: u32,
    instance_offset: u64,
    instances: u32,
    /// Original index in [`DrawPlan::batches`], used to resolve dynamic instance slots after pass sorting.
    plan_batch_index: usize,
    /// World-space AABB `(min, max)` enclosing all instances of this batch, or `None` when uncullable
    /// (sky batches, dynamic placements, or non-finite coordinates).
    bounds: Option<([f32; 3], [f32; 3])>,
    /// Precomputed world-space bounding sphere `(center, radius)` enclosing `bounds`, or `None` when
    /// uncullable (sky batches, dynamic placements, or non-finite coordinates).
    bounding_sphere: Option<([f32; 3], f32)>,
    /// Each instance's origin, for the back-to-front order of blended batches.
    origins: Vec<[f32; 3]>,
    /// Per-instance world-space AABB for blended batches (aligned with `origins` when `pass.blended()`,
    /// empty for non-blended batches). A `None` entry is uncullable.
    instance_bounds: Vec<Option<([f32; 3], [f32; 3])>>,
    /// Precomputed per-instance world-space bounding sphere for blended batches (aligned with
    /// `instance_bounds`, empty for non-blended batches).
    instance_spheres: Vec<Option<([f32; 3], f32)>>,
}

/// Camera pose snapshot used to avoid redundant dynamic-light frustum culling and GPU uploads
/// when the camera moves `<= 32 uu` and rotates `<= 3 deg` (**UNVERIFIED** host caching heuristic).
#[derive(Debug, Clone, Copy)]
struct LightCullCamera {
    eye: [f32; 3],
    forward: [f64; 3],
    up: [f64; 3],
    focal: f64,
}

/// Extracts camera orientation (`forward`, `up`, vertical `focal`) from a `view_proj` matrix
/// built by `frame::perspective_reverse_z*` * `frame::view_matrix`.
fn extract_camera_orientation(view_proj: &Mat4, eye: [f32; 3]) -> Option<LightCullCamera> {
    if !view_proj.is_finite() || !eye.iter().all(|c| c.is_finite()) {
        return None;
    }
    let fwd_raw = [
        f64::from(view_proj.cols[0][3]),
        f64::from(view_proj.cols[1][3]),
        f64::from(view_proj.cols[2][3]),
    ];
    let fwd_len_sq = fwd_raw[0] * fwd_raw[0] + fwd_raw[1] * fwd_raw[1] + fwd_raw[2] * fwd_raw[2];
    if !fwd_len_sq.is_finite() || fwd_len_sq <= 1e-12 {
        return None;
    }
    let inv_fwd = 1.0 / sqrt_f64(fwd_len_sq);
    let forward = [fwd_raw[0] * inv_fwd, fwd_raw[1] * inv_fwd, fwd_raw[2] * inv_fwd];

    let up_raw = [
        f64::from(view_proj.cols[0][1]),
        f64::from(view_proj.cols[1][1]),
        f64::from(view_proj.cols[2][1]),
    ];
    let up_len_sq = up_raw[0] * up_raw[0] + up_raw[1] * up_raw[1] + up_raw[2] * up_raw[2];
    if !up_len_sq.is_finite() || up_len_sq <= 1e-12 {
        return None;
    }
    let focal = sqrt_f64(up_len_sq);
    let inv_up = 1.0 / focal;
    let up = [up_raw[0] * inv_up, up_raw[1] * inv_up, up_raw[2] * inv_up];
    if !forward.iter().all(|c| c.is_finite()) || !up.iter().all(|c| c.is_finite()) || !focal.is_finite() {
        return None;
    }
    Some(LightCullCamera {
        eye,
        forward,
        up,
        focal,
    })
}

/// Returns `true` if `curr` moved `> 32 uu`, rotated `> 3 deg`, or changed FOV significantly from `prev`.
fn camera_moved_or_rotated(prev: LightCullCamera, curr: LightCullCamera) -> bool {
    let dx = f64::from(curr.eye[0]) - f64::from(prev.eye[0]);
    let dy = f64::from(curr.eye[1]) - f64::from(prev.eye[1]);
    let dz = f64::from(curr.eye[2]) - f64::from(prev.eye[2]);
    let move_sq = dx * dx + dy * dy + dz * dz;
    if !move_sq.is_finite() || move_sq > LIGHT_CULL_MOVE_THRESHOLD_SQ_UU {
        return true;
    }
    let fwd_dot = prev.forward[0] * curr.forward[0]
        + prev.forward[1] * curr.forward[1]
        + prev.forward[2] * curr.forward[2];
    let up_dot = prev.up[0] * curr.up[0] + prev.up[1] * curr.up[1] + prev.up[2] * curr.up[2];
    if !fwd_dot.is_finite()
        || fwd_dot < LIGHT_CULL_ROTATION_COS_THRESHOLD
        || !up_dot.is_finite()
        || up_dot < LIGHT_CULL_ROTATION_COS_THRESHOLD
    {
        return true;
    }
    (curr.focal - prev.focal).abs() > 1e-2
}

/// Cached scene dynamic lights and reusable per-frame culling/packing scratch buffers on [`SceneRenderer`].
struct DynamicLightCache {
    cached_lights: Vec<DynamicLight>,
    visible_indices: Vec<usize>,
    pack_scratch: Vec<u8>,
    max_dynamic_lights: usize,
    dirty: bool,
    initialized: bool,
    has_encoded_frame: bool,
    last_cull_camera: Option<LightCullCamera>,
}

impl DynamicLightCache {
    fn new(max_dynamic_lights: usize) -> Self {
        Self {
            cached_lights: Vec::new(),
            visible_indices: Vec::new(),
            pack_scratch: vec![0u8; LIGHTS_BUFFER_BYTES as usize],
            max_dynamic_lights: max_dynamic_lights.min(MAX_DYNAMIC_LIGHTS),
            dirty: false,
            initialized: false,
            has_encoded_frame: false,
            last_cull_camera: None,
        }
    }
}

/// GPU location and template state for one section instance of a dynamic-capable placement.
struct DynamicInstanceSlot {
    byte_offset: u64,
    light_ok: bool,
    shadow_ok: bool,
    template: Instance,
    /// Unhidden world transform restored when [`SceneRenderer::set_actor_visibility`] sets `visible = true`.
    saved_world: Mat4,
    /// Unhidden normal matrix paired with `saved_world`.
    saved_normal: [[f32; 3]; 3],
    /// Live visibility flag (`false` renders with a zero-scaled degenerate transform).
    visible: bool,
    /// Initial hidden state recorded at scene registration (`bHidden = true` actors start hidden).
    initially_hidden: bool,
    /// `true` when `visible` changed since the last GPU instance buffer write.
    visibility_dirty: bool,
    gpu_batch: Option<usize>,
    instance_index: usize,
}

/// Scales `daynight::compute_dominant_lightmap_tod`'s `B^2 / B_lm` output back to linear `B / B_lm`
/// when `sun_brightness > 1.0` so high-sun maps like `Glacial_P` (`B = 3.0`) avoid 3x dominant
/// bounce oversaturation while staying exact for `B <= 1.0` (`UNVERIFIED` live).
fn normalize_dominant_lightmap_tod(raw_d_tod: [f32; 3], sun_brightness: f32) -> [f32; 3] {
    let inv_b = if sun_brightness.is_finite() && sun_brightness > 1.0 { 1.0 / sun_brightness } else { 1.0 };
    raw_d_tod.map(|c| c * inv_b)
}

/// Evaluates `f` with an ASCII-lowercased view of `key`, using zero heap allocations for keys up
/// to 256 bytes (the hot path for dynamic actor visibility lookups).
fn with_ascii_lowercase_key<R>(key: &str, f: impl FnOnce(&str) -> R) -> R {
    if !key.bytes().any(|b| b.is_ascii_uppercase()) {
        return f(key);
    }
    let mut stack = [0u8; 256];
    if key.len() <= stack.len() {
        for (dst, &src) in stack.iter_mut().zip(key.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower) = std::str::from_utf8(&stack[..key.len()]) {
            return f(lower);
        }
    }
    let owned = key.to_ascii_lowercase();
    f(&owned)
}

/// Returns `true` when the upper 3x3 linear basis of `m` is degenerate zero-scaled (as written
/// by `DrawPlan` for actor-level `bHidden = true` dynamic `InterpActor` slots).
fn is_zero_scaled_world(m: &Mat4) -> bool {
    let mut mag_sq = 0.0f32;
    for c in 0..3 {
        for r in 0..3 {
            let v = m.cols[c][r];
            mag_sq += v * v;
        }
    }
    mag_sq <= 1e-12
}

/// Builds a degenerate zero-scaled matrix preserving `origin` (`cols[3]`) so a hidden dynamic
/// instance collapses to zero area without moving out of its placement cell.
fn zero_scaled_world_at(m: &Mat4) -> Mat4 {
    let o = m.cols[3];
    let z = [0.0_f32; 4];
    Mat4 { cols: [z, z, z, [o[0], o[1], o[2], 1.0]] }
}

struct LightAttenuationTarget {
    size: (u32, u32),
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct SceneCopyTargets {
    size: (u32, u32),
    _color_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    _depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
}

fn scene_copy_uniform_bytes(near_plane: f32, size: (u32, u32)) -> [u8; SCENE_COPY_UNIFORM_BYTES as usize] {
    let near = if near_plane.is_finite() && near_plane > 1e-4 {
        near_plane
    } else {
        crate::camera::NEAR
    };
    let w = (size.0.max(1)) as f32;
    let h = (size.1.max(1)) as f32;
    let mut out = [0u8; SCENE_COPY_UNIFORM_BYTES as usize];
    for (i, v) in [near, w, h, 0.0f32].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn aabb_intersects_sphere(min: [f32; 3], max: [f32; 3], center: [f32; 3], radius: f32) -> bool {
    if !radius.is_finite() || radius <= 0.0 {
        return false;
    }
    let mut dist_sq = 0.0f64;
    for i in 0..3 {
        let c = f64::from(center[i]);
        let lo = f64::from(min[i]);
        let hi = f64::from(max[i]);
        let d = if c < lo {
            lo - c
        } else if c > hi {
            c - hi
        } else {
            0.0
        };
        dist_sq += d * d;
    }
    let r = f64::from(radius);
    dist_sq.is_finite() && dist_sq <= r * r
}

/// Resize-invariant fullscreen pass bind groups cached across steady-state frames in
/// [`SceneRenderer::encode_with_backdrop_and_viewmodel_depth`], rebuilt only when
/// [`PostProcessPass::targets_generation`] changes on initial allocation or viewport resize.
struct CachedEncodeBindGroups {
    targets_gen: u64,
    light_attenuation_bg: wgpu::BindGroup,
    edge_apply_world_bg: wgpu::BindGroup,
    height_fog_bg: wgpu::BindGroup,
    scene_copy_bg: wgpu::BindGroup,
}

/// Cached foreground viewmodel `EdgeApply` bind group keyed by the active `vm_depth` view.
struct CachedVmEdgeBindGroup {
    vm_depth_view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

/// The uploaded scene and the pipelines that draw it.
pub struct SceneRenderer {
    format: wgpu::TextureFormat,
    shared_resources: Arc<SharedDeviceResources>,
    pipelines: DetMap<(Pass, bool, bool), wgpu::RenderPipeline>,
    depth_prepass_pipelines: DetMap<(bool, bool), wgpu::RenderPipeline>,
    globals: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    shadow_globals: wgpu::Buffer,
    shadow_globals_group: wgpu::BindGroup,
    _shadow_depth_texture: wgpu::Texture,
    shadow_depth_view: wgpu::TextureView,
    shadow_map_dim: u32,
    shadow_strength: f32,
    debug_pass_mode: DebugPassMode,
    decals_enabled: bool,
    terrain_shadow_bound: bool,
    terrain_sm3_bound: bool,
    has_borealis_mesh: bool,
    edge_apply_world_uniform: wgpu::Buffer,
    edge_apply_fg_uniform: wgpu::Buffer,
    height_fog_uniform: wgpu::Buffer,
    light_attenuation_uniform: wgpu::Buffer,
    light_attenuation_target: Option<LightAttenuationTarget>,
    scene_copy_uniform: wgpu::Buffer,
    scene_copy_targets: Option<SceneCopyTargets>,
    cached_encode_bgs: Option<CachedEncodeBindGroups>,
    cached_vm_edge_bg: Option<CachedVmEdgeBindGroup>,
    encode_bind_group_rebuilds: usize,
    live_overrides: LiveRenderOverrides,
    dynamic_light_count: AtomicUsize,
    light_cache: Mutex<DynamicLightCache>,
    dynamic_light_cull_distance_uu: f32,
    detail_cull_min_dist_uu: f32,
    detail_cull_tan_threshold: f32,
    shadow_opaque_scratch: Vec<usize>,
    shadow_masked_scratch: Vec<usize>,
    sky_visible_scratch: Vec<usize>,
    opaque_visible_scratch: Vec<usize>,
    masked_visible_scratch: Vec<usize>,
    blended_scratch: Vec<(usize, u32, [f32; 3])>,
    sm3_light_spheres_scratch: Vec<([f32; 3], f32)>,
    globals_group: wgpu::BindGroup,
    lighting: Lighting,
    sky_time_of_day: Option<f32>,
    material_groups: Vec<wgpu::BindGroup>,
    default_group: wgpu::BindGroup,
    /// Deduplicated lighting bind groups referenced via `lighting_slot_group`.
    lighting_groups: Vec<wgpu::BindGroup>,
    /// By lighting slot: index into `lighting_groups`.
    lighting_slot_group: Vec<u32>,
    default_lighting: wgpu::BindGroup,
    /// Merged GPU arena buffers holding per-vertex light map / `OverrideVertexColors` streams.
    vertex_light_arenas: Vec<wgpu::Buffer>,
    /// By lighting slot: sub-slice inside `vertex_light_arenas`.
    vertex_lights: Vec<Option<ArenaSlice>>,
    zero_light: wgpu::Buffer,
    /// Merged GPU arena buffers holding static mesh vertices and indices.
    vertex_arenas: Vec<wgpu::Buffer>,
    index_arenas: Vec<wgpu::Buffer>,
    meshes: Vec<GpuMesh>,
    instances: Option<wgpu::Buffer>,
    dynamic_instances: DetMap<ExportKey, Vec<DynamicInstanceSlot>>,
    actor_visibility_keys: DetMap<String, Vec<ExportKey>>,
    dirty_visibility_keys: Vec<ExportKey>,
    visibility_write_scratch: Vec<u8>,
    batches: Vec<GpuBatch>,
    terrain: Option<TerrainRenderer>,
    bsp: Option<BspRenderer>,
    postprocess: PostProcessPass,
    pending_vm_depth: Option<wgpu::TextureView>,
    last_depth_prepass_draws: usize,
    last_visible_draws: usize,
    last_culled_draws: usize,
    last_visible_blended: usize,
    last_culled_blended: usize,
    last_state_binds: StateBindStats,
    sm3_library: Option<Arc<Sm3ShaderLibrary>>,
    sm3_runtime: Option<Sm3RuntimeScene>,
    sm3_shaders_enabled: bool,
    last_sm3_frame_uniforms: Option<Sm3FrameUniforms>,
    pub upload: UploadStats,
}

/// Resolves one BSP batch's diffuse texture, optional normal map, and linear tint through `textures` using
/// pre-resolved [`BspMaterialPaths`] (lane V4 wiring; UNVERIFIED).
pub fn resolve_bsp_material_input(
    paths: Option<&BspMaterialPaths>,
    textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
) -> BspMaterialInput {
    let Some(paths) = paths else {
        return BspMaterialInput::fallback_neutral();
    };
    let mut pick_decoded = |candidates: &[crate::draw::DiffuseCandidate]| -> Option<TextureAsset> {
        let mut failed: Vec<String> = Vec::new();
        loop {
            let pick = pick_from(candidates, &|p| !failed.iter().any(|f| f == p))?;
            let path = pick.path.clone();
            match textures(&path) {
                Ok(tex) => return Some(tex),
                Err(_) => failed.push(path),
            }
        }
    };
    let diffuse = pick_decoded(&paths.diffuse);
    let normal_map = pick_decoded(&paths.normal);
    let tint = sanitize_rgb(paths.tint, [1.0, 1.0, 1.0]);
    BspMaterialInput::new(diffuse, normal_map, tint)
}

impl SceneRenderer {
    /// Uploads `plan` for drawing into `format` targets lit by `lighting`, decoding its textures through `textures`.
    /// `Err` for a target format the renderer does not draw into ([`capture_order`]), a buffer larger than the device
    /// allows, or more instances in a batch than a draw can count.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
    ) -> Result<SceneRenderer, String> {
        let mut wrapped = |path: &str| textures(path).map(GpuTexture::Rgba);
        Self::new_with_gpu_textures(device, queue, format, plan, lighting, &mut wrapped)
    }

    /// Uploads `plan` like [`SceneRenderer::new`], accepting native BC1/BC3 [`GpuTexture`] payloads when the device
    /// supports [`wgpu::Features::TEXTURE_COMPRESSION_BC`] and falling back to RGBA8 otherwise.
    pub fn new_with_gpu_textures(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
    ) -> Result<SceneRenderer, String> {
        let default_cache = GpuTextureDiskCache::default_dir().and_then(|dir| {
            let stamps = GpuTextureDiskCache::discover_install_source_stamps();
            (!stamps.is_empty()).then(|| (GpuTextureDiskCache::at_dir(dir), stamps))
        });
        let cache_arg = default_cache
            .as_ref()
            .map(|(cache, stamps)| (cache, stamps.as_slice()));
        Self::new_with_gpu_textures_cached(
            device, queue, format, plan, lighting, textures, cache_arg, None, false,
        )
    }

    /// Uploads `plan` like [`SceneRenderer::new_with_gpu_textures`] using an explicit
    /// [`GpuTextureDiskCache`] + source-file manifest `(cache, stamps)` and optional
    /// [`DeviceRenderCache`] (used by tests and warm multi-map launchers; strict
    /// `(path, len, mtime)` + checksum validation).
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_gpu_textures_with_cache(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
        cache: &GpuTextureDiskCache,
        stamps: &[SourceFileStamp],
        device_cache: Option<&DeviceRenderCache>,
    ) -> Result<SceneRenderer, String> {
        Self::new_with_gpu_textures_cached(
            device,
            queue,
            format,
            plan,
            lighting,
            textures,
            Some((cache, stamps)),
            device_cache,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_gpu_textures_cached(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
        disk_cache: Option<(&GpuTextureDiskCache, &[SourceFileStamp])>,
        device_cache: Option<&DeviceRenderCache>,
        persist_inline_textures: bool,
    ) -> Result<SceneRenderer, String> {
        if capture_order(format).is_none() {
            return Err(format!(
                "the renderer draws into 8-bit RGBA or BGRA targets, not {format:?}"
            ));
        }
        let max_buffer = device.limits().max_buffer_size;
        let fits = |what: &str, bytes: u64| {
            if bytes > max_buffer {
                Err(format!(
                    "{what} of {bytes} bytes exceed the device's {max_buffer}-byte buffers"
                ))
            } else {
                Ok(())
            }
        };

        // Pre-validate mesh vertex/index byte sizes before allocating GPU resources (preserves exact error checks).
        let mut mesh_v_lens = Vec::with_capacity(plan.meshes.len());
        let mut mesh_i_lens = Vec::with_capacity(plan.meshes.len());
        let mut total_vertex_bytes = 0u64;
        let mut total_index_bytes = 0u64;
        for m in &plan.meshes {
            let v_bytes = (m.vertices.len() as u64)
                .checked_mul(VERTEX_BYTES as u64)
                .ok_or("vertices size overflows")?;
            let i_bytes = (m.indices.len() as u64)
                .checked_mul(4)
                .ok_or("indices size overflows")?;
            fits("vertices", v_bytes)?;
            fits("indices", i_bytes)?;
            total_vertex_bytes += v_bytes;
            total_index_bytes += i_bytes;
            mesh_v_lens.push(v_bytes as usize);
            mesh_i_lens.push(i_bytes as usize);
        }

        // Pre-validate per-vertex lightmap streams and longest mesh zero-light buffer.
        let mut vlight_lens = Vec::with_capacity(plan.lightings.len());
        let mut total_vertex_light_bytes = 0u64;
        for l in &plan.lightings {
            let count = l
                .samples
                .as_deref()
                .map_or(0, |s| s.len())
                .max(l.override_colors.as_deref().map_or(0, |c| c.len()))
                .max(l.shadow_1d.as_deref().map_or(0, |s| s.len()));
            let bytes = (count as u64)
                .checked_mul(VERTEX_LIGHT_BYTES)
                .ok_or("vertex light buffer size overflows")?;
            fits("vertex light", bytes)?;
            total_vertex_light_bytes += bytes;
            vlight_lens.push(bytes as usize);
        }
        let longest = plan
            .meshes
            .iter()
            .map(|m| m.vertices.len())
            .max()
            .unwrap_or(1)
            .max(1);
        let zero_bytes = (longest as u64)
            .checked_mul(VERTEX_LIGHT_BYTES)
            .ok_or("the zero light buffer's size overflows")?;
        fits("the zero light buffer", zero_bytes)?;

        // Reuse shared WGSL shader module, bind group layouts, pipeline layouts, samplers, and 1x1
        // fallback textures via explicit `DeviceRenderCache` or active `Gpu` session ID (compiled
        // ONCE per device session without ever colliding across separate `wgpu::Instance` hubs).
        let shared = if let Some(explicit) = device_cache {
            Arc::clone(&explicit.0)
        } else if let Some(session_id) = crate::app::attaching_gpu_session_id() {
            SharedDeviceResources::get_or_create_for_session(session_id, device, queue)
        } else {
            Arc::new(SharedDeviceResources::create(device, queue))
        };

        let max_dimension = device.limits().max_texture_dimension_2d;
        let shadow_map_dim = DIRECTIONAL_SHADOW_MAP_SIZE.min(max_dimension).max(256);
        let shadow_depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("directional shadow depth"),
            size: wgpu::Extent3d {
                width: shadow_map_dim,
                height: shadow_map_dim,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_depth_view = shadow_depth_texture.create_view(&Default::default());
        // Clear the directional shadow depth map to 1.0 once at startup so its initial layout is
        // valid even on frames where directional shadowing is disabled.
        {
            let mut init_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("init directional shadow depth"),
            });
            let _ = init_enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear directional shadow depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            queue.submit([init_enc.finish()]);
        }
        let shadow_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("directional shadow globals"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("directional shadow globals"),
            layout: &shared.shadow_globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_globals.as_entire_binding(),
            }],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let edge_apply_world_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("edge apply world uniforms"),
            size: EDGE_APPLY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let edge_apply_fg_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("edge apply fg uniforms"),
            size: EDGE_APPLY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let height_fog_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("height fog uniforms"),
            size: HEIGHT_FOG_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let light_attenuation_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light attenuation uniforms"),
            size: LIGHT_ATTENUATION_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_copy_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene color/depth copy uniforms"),
            size: SCENE_COPY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (empty_lights, _) = pack_dynamic_lights(&[]);
        let lights_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("dynamic lights"),
            contents: &empty_lights,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &shared.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&shadow_depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&shared.shadow_sampler),
                },
            ],
        });

        let mut upload = UploadStats::default();
        let supports_bc = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);

        // Pre-scan translucent non-grafitto slots so opaque-alpha checks only run on textures that
        // actually need `translucent_without_alpha` (~5% of textures instead of all 394).
        let mut translucent_paths: DetSet<&str> = DetSet::new();
        for slot in &plan.slots {
            if Pass::of(Some(slot)) == Pass::Translucent
                && !crate::material::is_grafitto_decal_slot(&slot.path)
            {
                for c in &slot.diffuse {
                    translucent_paths.insert(c.path.as_str());
                }
            }
        }

        // Load warm on-disk pre-decoded texture/lightmap pack when enabled and manifest-verified.
        let pack_key = disk_cache.map(|_| GpuTextureDiskCache::plan_pack_key(plan));
        let mut warm_pack: Option<DetMap<String, CachedGpuTexture>> =
            match (disk_cache, pack_key.as_deref()) {
                (Some((cache, stamps)), Some(key)) => cache.load_pack(key, stamps),
                _ => None,
            };
        let cache_was_hit = warm_pack.is_some();
        let mut to_persist: DetMap<String, CachedGpuTexture> = DetMap::new();
        let mut saw_tfc_texture = false;

        // Resolve unique `(path, srgb, luma_as_alpha)` uploads and flush them in bounded parallel
        // staging batches (~24 MiB) via `copy_buffer_to_texture` (eliminating ~3,800 individual
        // StagingBuffer allocations from `queue.write_texture`).
        let mut tex_key_to_id: DetMap<(String, bool, bool), Option<usize>> = DetMap::new();
        let mut finished_views: Vec<Option<(wgpu::TextureView, bool)>> = Vec::new();
        let mut pending_batch: Vec<PendingTextureUpload> = Vec::new();
        let mut pending_batch_bytes: usize = 0;

        let mut resolve_tex = |path: &str,
                               srgb: bool,
                               luma_as_alpha: bool,
                               upload: &mut UploadStats,
                               finished_views: &mut Vec<Option<(wgpu::TextureView, bool)>>,
                               pending_batch: &mut Vec<PendingTextureUpload>,
                               pending_batch_bytes: &mut usize|
         -> Option<usize> {
            let key = (path.to_string(), srgb, luma_as_alpha);
            if let Some(existing) = tex_key_to_id.get(&key) {
                return *existing;
            }
            let fetched: Option<(CachedGpuTexture, bool)> = if let Some(cached) =
                warm_pack.as_mut().and_then(|m| m.get(path).cloned())
            {
                Some((cached, true))
            } else {
                textures(path).ok().and_then(|gpu_tex| {
                    CachedGpuTexture::from_gpu_texture(
                        gpu_tex,
                        max_dimension,
                        supports_bc && !luma_as_alpha,
                    )
                })
            };
            let Some((cached_tex, from_tfc)) = fetched else {
                upload.textures_failed += 1;
                tex_key_to_id.insert(key, None);
                return None;
            };
            if from_tfc {
                saw_tfc_texture = true;
            }
            if disk_cache.is_some()
                && !cache_was_hit
                && (persist_inline_textures || from_tfc)
                && !to_persist.contains_key(path)
            {
                to_persist.insert(path.to_string(), cached_tex.clone());
            }
            let tex_id = finished_views.len();
            finished_views.push(None);
            let need_alpha_check = !luma_as_alpha && translucent_paths.contains(path);
            let payload_bytes = cached_tex.total_payload_bytes();
            pending_batch.push(PendingTextureUpload {
                tex_id,
                tex: cached_tex,
                srgb,
                luma_as_alpha,
                need_alpha_check,
            });
            *pending_batch_bytes += payload_bytes;
            tex_key_to_id.insert(key, Some(tex_id));
            if *pending_batch_bytes >= TEXTURE_STAGING_BATCH_BYTES {
                flush_texture_batch(
                    device,
                    queue,
                    supports_bc,
                    max_buffer,
                    pending_batch,
                    finished_views,
                    upload,
                );
                *pending_batch_bytes = 0;
            }
            Some(tex_id)
        };

        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        enum TexRef {
            Grey,
            White,
            WhiteLinear,
            BlackSrgb,
            FlatNormal,
            Uploaded(usize),
        }

        struct PendingMaterialSlot {
            colour: TexRef,
            data: TexRef,
            normal: TexRef,
            emissive: TexRef,
            specular: TexRef,
            params: Vec<u8>,
            check_translucent_opaque: Option<usize>,
            pre_skipped: bool,
        }

        let mut pending_slots: Vec<PendingMaterialSlot> = Vec::with_capacity(plan.slots.len());
        let mut sky_complete = Vec::with_capacity(plan.slots.len());
        let mut has_borealis_mesh = false;
        for slot in &plan.slots {
            let pass = Pass::of(Some(slot));
            if let Some(sky) = &slot.sky {
                let strip = resolve_tex(
                    &sky.strip,
                    true,
                    false,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                );
                let clouds = resolve_tex(
                    &sky.clouds,
                    true,
                    false,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                );
                // Optional probe for `Mat_SkyTimeOfDay_Master` `Masks` (`Sky_Multi2`) without
                // incrementing `upload.textures_failed` when absent in synthetic scenes.
                let mut masks_id: Option<usize> = None;
                let mut mask_candidates: Vec<String> = slot
                    .diffuse
                    .iter()
                    .filter(|c| {
                        let lo = c.path.to_ascii_lowercase();
                        lo.contains("sky_multi") || lo.contains("masks")
                    })
                    .map(|c| c.path.clone())
                    .collect();
                if let Some((pkg_prefix, _)) = sky.strip.split_once(':') {
                    mask_candidates.push(format!("{pkg_prefix}:Prop_Skybox.Textures.Sky_Multi2"));
                    mask_candidates.push(format!("{pkg_prefix}:Common_Materials.Sky.Sky_Multi2"));
                    mask_candidates.push(format!("{pkg_prefix}:Common_Textures.Sky.Sky_Multi2"));
                    mask_candidates.push("Prop_Skybox.Textures.Sky_Multi2".into());
                    mask_candidates.push("Common_Materials.Sky.Sky_Multi2".into());
                    mask_candidates.push("Common_Textures.Sky.Sky_Multi2".into());
                } else {
                    let strip_lo = sky.strip.to_ascii_lowercase();
                    if strip_lo.contains("transition") || strip_lo.contains("prop_skybox") {
                        mask_candidates.push("Prop_Skybox.Textures.Sky_Multi2".into());
                        mask_candidates.push("Common_Materials.Sky.Sky_Multi2".into());
                        mask_candidates.push("Common_Textures.Sky.Sky_Multi2".into());
                    }
                }
                for cand in &mask_candidates {
                    let prev_failed = upload.textures_failed;
                    if let Some(id) = resolve_tex(
                        cand,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        masks_id = Some(id);
                        break;
                    }
                    upload.textures_failed = prev_failed;
                }
                let params = material_bytes_with_sky_time_of_day(
                    Some(slot),
                    pass,
                    0.0,
                    [0.0; 3],
                    masks_id.is_some(),
                    lighting.sky_time_of_day(),
                );
                sky_complete.push(strip.is_some() && clouds.is_some());
                pending_slots.push(PendingMaterialSlot {
                    colour: strip.map_or(TexRef::Grey, TexRef::Uploaded),
                    data: clouds.map_or(TexRef::Grey, TexRef::Uploaded),
                    normal: TexRef::FlatNormal,
                    emissive: masks_id.map_or(TexRef::BlackSrgb, TexRef::Uploaded),
                    specular: TexRef::WhiteLinear,
                    params,
                    check_translucent_opaque: None,
                    pre_skipped: false,
                });
                continue;
            }
            sky_complete.push(false);
            let is_borealis = is_borealis_aurora_slot(&slot.path);
            if is_borealis {
                has_borealis_mesh = true;
            }

            let non_stub_normals: Vec<_> = slot
                .normal_candidates
                .iter()
                .filter(|c| !c.stub)
                .cloned()
                .collect();
            let (normal_ref, normal_strength) = if non_stub_normals.is_empty() {
                (TexRef::FlatNormal, 0.0f32)
            } else {
                let mut failed_nrm: Vec<String> = Vec::new();
                let picked_nrm = loop {
                    let Some(pick) =
                        pick_from(&non_stub_normals, &|p| !failed_nrm.iter().any(|f| f == p))
                    else {
                        break None;
                    };
                    let path = pick.path.clone();
                    match resolve_tex(
                        &path,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        Some(id) => break Some(id),
                        None => failed_nrm.push(path),
                    }
                };
                match picked_nrm {
                    Some(id) => {
                        upload.normal_maps += 1;
                        (TexRef::Uploaded(id), 1.0f32)
                    }
                    None => (TexRef::FlatNormal, 0.0f32),
                }
            };

            let sanitized_emissive = sanitize_rgb(slot.emissive_color, [0.0; 3]);
            let has_emissive_color = sanitized_emissive.iter().any(|&c| c > 0.0);
            let non_stub_emissive: Vec<_> = slot
                .emissive_candidates
                .iter()
                .filter(|c| !c.stub)
                .cloned()
                .collect();
            let allow_constant_over_stub =
                crate::material::is_switch_dome_emissive_slot(&slot.path);
            let (emissive_ref, effective_emissive_color) = if !has_emissive_color {
                (TexRef::BlackSrgb, [0.0; 3])
            } else if slot.emissive_candidates.is_empty()
                || (non_stub_emissive.is_empty() && allow_constant_over_stub)
            {
                (TexRef::White, sanitized_emissive)
            } else if non_stub_emissive.is_empty() {
                (TexRef::BlackSrgb, [0.0; 3])
            } else {
                let mut failed_emis: Vec<String> = Vec::new();
                let picked_emis = loop {
                    let Some(pick) = pick_from(&non_stub_emissive, &|p| {
                        !failed_emis.iter().any(|f| f == p)
                    }) else {
                        break None;
                    };
                    let path = pick.path.clone();
                    match resolve_tex(
                        &path,
                        true,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        Some(id) => break Some(id),
                        None => failed_emis.push(path),
                    }
                };
                match picked_emis {
                    Some(id) => {
                        upload.emissive_maps += 1;
                        (TexRef::Uploaded(id), sanitized_emissive)
                    }
                    None => (TexRef::BlackSrgb, [0.0; 3]),
                }
            };

            let non_stub_spec: Vec<_> = slot
                .specular_candidates
                .iter()
                .filter(|c| !c.stub)
                .cloned()
                .collect();
            let (specular_ref, has_specular_map) = if non_stub_spec.is_empty() {
                (TexRef::WhiteLinear, false)
            } else {
                let mut failed_spec: Vec<String> = Vec::new();
                let picked_spec = loop {
                    let Some(pick) =
                        pick_from(&non_stub_spec, &|p| !failed_spec.iter().any(|f| f == p))
                    else {
                        break None;
                    };
                    let path = pick.path.clone();
                    match resolve_tex(
                        &path,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        Some(id) => break Some(id),
                        None => failed_spec.push(path),
                    }
                };
                match picked_spec {
                    Some(id) => {
                        upload.specular_maps += 1;
                        (TexRef::Uploaded(id), true)
                    }
                    None => (TexRef::WhiteLinear, false),
                }
            };

            let recalibrated_emissive = crate::material::bloom_recalibrated_emissive_color(
                &slot.path,
                effective_emissive_color,
            );
            // Resolve optional W8-4 master-material secondary textures (`p_Masks` for Master_World
            // sw_Colorize, `p_SnowDiffuse` + `WaterHqNoise_Gray` for Master_Rocks, `Snow_Dif` for
            // Master_IglooWalls) without inflating `upload.textures_failed` if absent in synthetic scenes.
            let mut extras_tex = ExtraTexAvailability::default();
            let mut extra_data_ref: Option<TexRef> = None;
            let mut extra_spec_ref: Option<TexRef> = None;
            if let Some(extra) = slot.extra.as_deref() {
                if let Some(igloo) = &extra.master_igloo_walls {
                    if let Some(snow_path) = igloo.snow_detail_diffuse.as_deref() {
                        let prev_failed = upload.textures_failed;
                        if let Some(id) = resolve_tex(
                            snow_path,
                            true,
                            false,
                            &mut upload,
                            &mut finished_views,
                            &mut pending_batch,
                            &mut pending_batch_bytes,
                        ) {
                            extra_data_ref = Some(TexRef::Uploaded(id));
                            extras_tex.has_igloo_snow = true;
                        } else {
                            upload.textures_failed = prev_failed;
                        }
                    }
                } else if let Some(rocks) = &extra.master_rocks {
                    if rocks.enable_snow_on_top {
                        if let Some(snow_path) = rocks.snow_diffuse_texture.as_deref() {
                            let prev_failed = upload.textures_failed;
                            if let Some(id) = resolve_tex(
                                snow_path,
                                true,
                                false,
                                &mut upload,
                                &mut finished_views,
                                &mut pending_batch,
                                &mut pending_batch_bytes,
                            ) {
                                extra_data_ref = Some(TexRef::Uploaded(id));
                                extras_tex.has_rocks_snow = true;
                            } else {
                                upload.textures_failed = prev_failed;
                            }
                        }
                        if let Some(noise_path) = rocks.noise_texture.as_deref() {
                            let prev_failed = upload.textures_failed;
                            if let Some(id) = resolve_tex(
                                noise_path,
                                false,
                                false,
                                &mut upload,
                                &mut finished_views,
                                &mut pending_batch,
                                &mut pending_batch_bytes,
                            ) {
                                extra_spec_ref = Some(TexRef::Uploaded(id));
                                extras_tex.has_rocks_noise = true;
                            } else {
                                upload.textures_failed = prev_failed;
                            }
                        }
                    }
                } else if let Some(mw) = &extra.master_world_colorize
                    && let Some(masks_path) = mw.masks_texture.as_deref()
                {
                    let prev_failed = upload.textures_failed;
                    if let Some(id) = resolve_tex(
                        masks_path,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        extra_data_ref = Some(TexRef::Uploaded(id));
                        extras_tex.has_mw_masks = true;
                    } else {
                        upload.textures_failed = prev_failed;
                    }
                }
            }
            let final_specular_ref = extra_spec_ref.unwrap_or(specular_ref);
            let params = material_bytes_with_extras(
                Some(slot),
                pass,
                normal_strength,
                recalibrated_emissive,
                has_specular_map,
                None,
                extras_tex,
            );
            if slot.constant.is_some() {
                pending_slots.push(PendingMaterialSlot {
                    colour: TexRef::White,
                    data: extra_data_ref.unwrap_or(TexRef::Grey),
                    normal: normal_ref,
                    emissive: emissive_ref,
                    specular: final_specular_ref,
                    params,
                    check_translucent_opaque: None,
                    pre_skipped: false,
                });
                continue;
            }
            if slot.diffuse.is_empty() {
                pending_slots.push(PendingMaterialSlot {
                    colour: TexRef::Grey,
                    data: extra_data_ref.unwrap_or(TexRef::Grey),
                    normal: normal_ref,
                    emissive: emissive_ref,
                    specular: final_specular_ref,
                    params,
                    check_translucent_opaque: None,
                    pre_skipped: false,
                });
                continue;
            }
            let is_world_map = crate::material::is_world_map_slot(&slot.path);
            let is_mountain_distant = crate::material::is_mountain_distant_slot(&slot.path);
            let is_grafitto_decal = crate::material::is_grafitto_decal_slot(&slot.path);
            let best = pick_from(&slot.diffuse, &|_| true).map(|c| c.path.clone());
            let mut failed: Vec<String> = Vec::new();
            let chosen = loop {
                let Some(pick) = pick_from(&slot.diffuse, &|p| !failed.iter().any(|f| f == p))
                else {
                    break None;
                };
                let path = pick.path.clone();
                let luma_as_alpha = pass == Pass::Translucent
                    && path.to_ascii_lowercase().ends_with("round_sphere_dif");
                let upload_srgb = !is_world_map;
                match resolve_tex(
                    &path,
                    upload_srgb,
                    luma_as_alpha,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                ) {
                    Some(id) => break Some((path, id)),
                    None => failed.push(path),
                }
            };
            match chosen {
                Some((path, colour_id)) => {
                    if best.as_deref() != Some(path.as_str()) {
                        upload.fallbacks += 1;
                    }
                    let data_ref = if is_mountain_distant {
                        let snow_cand = slot.diffuse.iter().find(|c| {
                            c.path
                                .rsplit_once(':')
                                .map_or(c.path.as_str(), |(_, tail)| tail)
                                .eq_ignore_ascii_case(crate::material::MAT_MOUNTAIN_SNOW_TEXTURE)
                        });
                        snow_cand
                            .and_then(|c| {
                                resolve_tex(
                                    &c.path,
                                    true,
                                    false,
                                    &mut upload,
                                    &mut finished_views,
                                    &mut pending_batch,
                                    &mut pending_batch_bytes,
                                )
                            })
                            .map_or(TexRef::Uploaded(colour_id), TexRef::Uploaded)
                    } else if is_borealis {
                        let mut caustic_id = slot
                            .diffuse
                            .iter()
                            .find(|c| c.path.to_ascii_lowercase().contains("caustic"))
                            .and_then(|c| {
                                let prev_failed = upload.textures_failed;
                                let id = resolve_tex(
                                    &c.path,
                                    false,
                                    false,
                                    &mut upload,
                                    &mut finished_views,
                                    &mut pending_batch,
                                    &mut pending_batch_bytes,
                                );
                                if id.is_none() {
                                    upload.textures_failed = prev_failed;
                                }
                                id
                            });
                        if caustic_id.is_none() {
                            let prev_failed = upload.textures_failed;
                            caustic_id = resolve_tex(
                                "FX_ENV_Misc.Textures.Caustic_Dif",
                                false,
                                false,
                                &mut upload,
                                &mut finished_views,
                                &mut pending_batch,
                                &mut pending_batch_bytes,
                            );
                            if caustic_id.is_none() {
                                upload.textures_failed = prev_failed;
                            }
                        }
                        caustic_id.map_or(TexRef::WhiteLinear, TexRef::Uploaded)
                    } else {
                        extra_data_ref.unwrap_or(TexRef::Grey)
                    };
                    let check_translucent_opaque = (pass == Pass::Translucent
                        && !is_grafitto_decal
                        && slot.extra.as_deref().is_none_or(|e| e.decal_spec.is_none()))
                    .then_some(colour_id);
                    pending_slots.push(PendingMaterialSlot {
                        colour: TexRef::Uploaded(colour_id),
                        data: data_ref,
                        normal: normal_ref,
                        emissive: emissive_ref,
                        specular: final_specular_ref,
                        params,
                        check_translucent_opaque,
                        pre_skipped: false,
                    });
                }
                None => {
                    upload.grey_materials += 1;
                    let pre_skipped = if pass.blended() {
                        upload.blended_undecoded += 1;
                        true
                    } else {
                        false
                    };
                    pending_slots.push(PendingMaterialSlot {
                        colour: TexRef::Grey,
                        data: TexRef::Grey,
                        normal: normal_ref,
                        emissive: emissive_ref,
                        specular: specular_ref,
                        params,
                        check_translucent_opaque: None,
                        pre_skipped,
                    });
                }
            }
        }

        // Resolve baked lightmap/shadowmap texture candidates into the same batched uploader.
        struct PendingLightingSlot {
            c0: Option<usize>,
            c1: Option<usize>,
            shadow: Option<usize>,
        }
        let mut pending_lightings = Vec::with_capacity(plan.lightings.len());
        let mut lighting_ok = Vec::with_capacity(plan.lightings.len());
        for l in &plan.lightings {
            let mut fetch_opt = |key: &Option<String>, srgb: bool| match key {
                Some(k) => resolve_tex(
                    k,
                    srgb,
                    false,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                )
                .map(Some)
                .ok_or(()),
                None => Ok(None),
            };
            let c0 = fetch_opt(&l.textures[0], true);
            let c1 = fetch_opt(&l.textures[1], true);
            let shadow = fetch_opt(&l.shadow, false);
            let light_ok = c0.is_ok() && c1.is_ok();
            let shadow_ok = shadow.is_ok();
            if !light_ok || !shadow_ok {
                upload.lighting_failed += 1;
            }
            pending_lightings.push(PendingLightingSlot {
                c0: c0.ok().flatten(),
                c1: c1.ok().flatten(),
                shadow: shadow.ok().flatten(),
            });
            lighting_ok.push((light_ok, shadow_ok));
        }

        // Final parallel texture staging + batched GPU copy submit.
        flush_texture_batch(
            device,
            queue,
            supports_bc,
            max_buffer,
            &mut pending_batch,
            &mut finished_views,
            &mut upload,
        );
        drop(warm_pack);

        // Persist freshly decoded TFC/explicit texture pack to disk cache for future warm launches.
        if let (Some((cache, stamps)), Some(key)) = (disk_cache, pack_key.as_deref())
            && !cache_was_hit
            && !to_persist.is_empty()
            && (persist_inline_textures || saw_tfc_texture)
        {
            let _ = cache.save_pack(key, stamps, &to_persist);
        }
        drop(to_persist);

        // Build ONE aligned material uniform arena buffer (instead of ~400 separate uniform buffers)
        // and create deduplicated material bind groups.
        let min_uniform_align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let mat_stride = MATERIAL_BYTES.div_ceil(min_uniform_align) * min_uniform_align;
        let default_mat_params = material_bytes(None, Pass::Opaque, 0.0, [0.0; 3], false);
        let uniform_chunk_cap =
            ((max_buffer.min(16 * 1024 * 1024)) / mat_stride).max(1) * mat_stride;
        let total_mat_entries = 1 + pending_slots.len();
        let mut mat_uniform_chunks: Vec<Vec<u8>> = Vec::new();
        let mut mat_uniform_locs: Vec<(usize, u64)> = Vec::with_capacity(total_mat_entries);
        let mut push_mat_uniform = |params: &[u8]| {
            let need_new = match mat_uniform_chunks.last() {
                None => true,
                Some(buf) => (buf.len() as u64) + mat_stride > uniform_chunk_cap,
            };
            if need_new {
                mat_uniform_chunks.push(Vec::new());
            }
            let chunk_idx = mat_uniform_chunks.len() - 1;
            let chunk = mat_uniform_chunks.last_mut().expect("uniform chunk");
            let offset = chunk.len() as u64;
            chunk.extend_from_slice(params);
            chunk.resize((offset + mat_stride) as usize, 0u8);
            mat_uniform_locs.push((chunk_idx, offset));
        };
        push_mat_uniform(&default_mat_params);
        for slot in &pending_slots {
            push_mat_uniform(&slot.params);
        }
        let mat_uniform_arenas: Vec<wgpu::Buffer> = mat_uniform_chunks
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("material uniform arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::UNIFORM,
                })
            })
            .collect();
        let mat_binding_size = NonZeroU64::new(MATERIAL_BYTES);
        let view_of = |r: TexRef| -> &wgpu::TextureView {
            match r {
                TexRef::Grey => &shared.grey,
                TexRef::White => &shared.white,
                TexRef::WhiteLinear => &shared.white_linear,
                TexRef::BlackSrgb => &shared.black_srgb,
                TexRef::FlatNormal => &shared.flat_normal,
                TexRef::Uploaded(id) => finished_views[id]
                    .as_ref()
                    .map_or(&shared.grey, |(v, _)| v),
            }
        };
        let make_material_group = |colour: TexRef,
                                   data: TexRef,
                                   normal: TexRef,
                                   emissive: TexRef,
                                   specular: TexRef,
                                   uniform_loc: (usize, u64)| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("material"),
                layout: &shared.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view_of(colour)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&shared.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(view_of(data)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &mat_uniform_arenas[uniform_loc.0],
                            offset: uniform_loc.1,
                            size: mat_binding_size,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&shared.clamp_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(view_of(normal)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(view_of(emissive)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(view_of(specular)),
                    },
                ],
            })
        };
        let default_group = make_material_group(
            TexRef::Grey,
            TexRef::Grey,
            TexRef::FlatNormal,
            TexRef::BlackSrgb,
            TexRef::WhiteLinear,
            mat_uniform_locs[0],
        );
        let mut material_groups = Vec::with_capacity(pending_slots.len());
        let mut skipped = vec![false; pending_slots.len()];
        for (index, slot) in pending_slots.iter().enumerate() {
            let mut is_skipped = slot.pre_skipped;
            if let Some(colour_id) = slot.check_translucent_opaque
                && finished_views[colour_id].as_ref().is_some_and(|(_, opaque)| *opaque)
            {
                upload.translucent_without_alpha += 1;
                is_skipped = true;
            }
            skipped[index] = is_skipped;
            material_groups.push(make_material_group(
                slot.colour,
                slot.data,
                slot.normal,
                slot.emissive,
                slot.specular,
                mat_uniform_locs[index + 1],
            ));
        }
        upload.slots = material_groups.len();
        drop(pending_slots);

        // Deduplicate lighting bind groups by resolved `(c0, c1, shadow)` texture IDs so hundreds
        // of per-vertex lightmap slots sharing fallback atlases create only ONE bind group.
        let mut lighting_groups: Vec<wgpu::BindGroup> = Vec::new();
        let mut lighting_slot_group: Vec<u32> = Vec::with_capacity(pending_lightings.len());
        let mut lighting_dedup: DetMap<(Option<usize>, Option<usize>, Option<usize>), u32> =
            DetMap::new();
        for l in &pending_lightings {
            let key = (l.c0, l.c1, l.shadow);
            let gid = if let Some(&existing) = lighting_dedup.get(&key) {
                existing
            } else {
                let c0 = l.c0.map_or(&shared.black_srgb, |id| {
                    finished_views[id]
                        .as_ref()
                        .map_or(&shared.black_srgb, |(v, _)| v)
                });
                let c1 = l.c1.map_or(&shared.black_srgb, |id| {
                    finished_views[id]
                        .as_ref()
                        .map_or(&shared.black_srgb, |(v, _)| v)
                });
                let shadow = l.shadow.map_or(&shared.white_linear, |id| {
                    finished_views[id]
                        .as_ref()
                        .map_or(&shared.white_linear, |(v, _)| v)
                });
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lighting"),
                    layout: &shared.lighting_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(c0),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(c1),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(shadow),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&shared.clamp_sampler),
                        },
                    ],
                });
                let new_id = u32::try_from(lighting_groups.len())
                    .map_err(|_| "lighting bind group count overflows u32")?;
                lighting_groups.push(group);
                lighting_dedup.insert(key, new_id);
                new_id
            };
            lighting_slot_group.push(gid);
        }
        upload.lightings = lighting_slot_group.len();
        upload.vertex_light_bytes = total_vertex_light_bytes;
        upload.vertex_bytes = total_vertex_bytes;
        upload.index_bytes = total_index_bytes;
        upload.meshes = plan.meshes.len();

        // Build batch metadata and identify the exact set of pipeline variants needed by `plan`.
        let mesh_bounds: Vec<Option<([f32; 3], [f32; 3])>> =
            plan.meshes.iter().map(MeshData::local_bounds).collect();
        let mut dynamic_plan_batches: DetSet<usize> = DetSet::new();
        for refs in plan.dynamic_placements.values() {
            for r in refs {
                dynamic_plan_batches.insert(r.batch);
            }
        }
        let total_instances_est: usize = plan.batches.iter().map(|b| b.instances.len()).sum();
        let mut instance_data =
            Vec::with_capacity(total_instances_est.saturating_mul(INSTANCE_BYTES as usize));
        let mut batches = Vec::with_capacity(plan.batches.len());
        let mut batch_upload_info: DetMap<usize, (u64, bool, bool)> = DetMap::new();
        let mut needed_scene_keys: BTreeSet<(Pass, bool, bool)> = BTreeSet::new();
        let mut needed_depth_keys: BTreeSet<(bool, bool)> = BTreeSet::new();

        for (plan_batch_index, b) in plan.batches.iter().enumerate() {
            let Some(range) = plan
                .meshes
                .get(b.key.mesh as usize)
                .and_then(|m| m.sections.get(b.key.section as usize))
            else {
                continue;
            };
            let slot = b.key.material.and_then(|m| plan.slots.get(m as usize));
            if b.key
                .material
                .and_then(|m| skipped.get(m as usize))
                .copied()
                .unwrap_or(false)
            {
                upload.skipped_instances += b.instances.len();
                continue;
            }
            let pass = Pass::of(slot);
            if pass == Pass::Sky
                && b.key
                    .material
                    .and_then(|m| sky_complete.get(m as usize))
                    .copied()
                    .unwrap_or(false)
            {
                upload.sky_batches += 1;
            }
            needed_scene_keys.insert((pass, b.key.two_sided, b.key.mirrored));
            if pass == Pass::Opaque {
                needed_depth_keys.insert((b.key.two_sided, b.key.mirrored));
            }
            let instance_offset = instance_data.len() as u64;
            let (light_ok, shadow_ok) = b
                .key
                .lighting
                .and_then(|l| lighting_ok.get(l as usize))
                .copied()
                .unwrap_or((false, false));
            for i in &b.instances {
                instance_bytes(i, light_ok, shadow_ok, &mut instance_data);
            }
            let is_dynamic = dynamic_plan_batches.contains(&plan_batch_index);
            let bounds = if pass == Pass::Sky || is_dynamic {
                None
            } else {
                b.bounds
            };
            let bounding_sphere = bounds.and_then(|(min, max)| aabb_bounding_sphere(min, max));
            let instance_bounds = if pass.blended() {
                if is_dynamic {
                    vec![None; b.instances.len()]
                } else {
                    let local = mesh_bounds.get(b.key.mesh as usize).copied().flatten();
                    b.instances
                        .iter()
                        .map(|i| local.and_then(|lb| transform_aabb(lb, &i.world)))
                        .collect()
                }
            } else {
                Vec::new()
            };
            let instance_spheres = if pass.blended() {
                instance_bounds
                    .iter()
                    .map(|ib| ib.and_then(|(min, max)| aabb_bounding_sphere(min, max)))
                    .collect()
            } else {
                Vec::new()
            };
            let is_decal = slot.is_some_and(|s| s.extra.as_deref().is_some_and(|e| e.is_decal));
            batch_upload_info.insert(plan_batch_index, (instance_offset, light_ok, shadow_ok));
            batches.push(GpuBatch {
                key: b.key,
                pass,
                is_decal,
                first_index: range.first_index,
                index_count: range.index_count,
                instance_offset,
                instances: u32::try_from(b.instances.len())
                    .map_err(|_| format!("a batch of {} instances", b.instances.len()))?,
                plan_batch_index,
                bounds,
                bounding_sphere,
                origins: b
                    .instances
                    .iter()
                    .map(|i| [i.world.cols[3][0], i.world.cols[3][1], i.world.cols[3][2]])
                    .collect(),
                instance_bounds,
                instance_spheres,
            });
        }
        // Frame order: sky, opaque (and masked), then the blended passes; within each pass, sort by
        // pipeline state (two_sided, mirrored), material bind group, lighting bind group, mesh buffers,
        // and section to minimize redundant GPU state switches during pass encoding.
        batches.sort_by_key(|b| {
            (
                b.pass,
                b.key.two_sided,
                b.key.mirrored,
                b.key.material,
                b.key.lighting,
                b.key.mesh,
                b.key.section,
            )
        });
        let mut plan_to_gpu_batch: DetMap<usize, usize> = DetMap::new();
        for (gpu_idx, b) in batches.iter().enumerate() {
            plan_to_gpu_batch.insert(b.plan_batch_index, gpu_idx);
        }

        // Optional clean-room runtime D3D9 SM3 -> WGSL material shader bridge (Lane SM3-LIVE-1;
        // gated by `OPENWILLOW_SM3_SHADERS`, with zero cost when disabled and seamless per-batch
        // fallback to Wave 8's WGSL pipeline for any unbound or incompatible shader).
        let sm3_shaders_enabled = sm3_shaders_enabled_from_env();
        let sm3_library = if sm3_shaders_enabled {
            Sm3ShaderLibrary::discover_default()
        } else {
            None
        };
        let sm3_runtime = if sm3_shaders_enabled
            && plan
                .slots
                .iter()
                .any(|s| s.extra.as_deref().and_then(|e| e.sm3.as_ref()).is_some())
            && let Some(sm3_lib) = sm3_library.as_ref()
        {
            let lm_view_for = |opt_id: Option<usize>, fallback: &'static str| -> &wgpu::TextureView {
                opt_id
                    .and_then(|id| finished_views.get(id).and_then(Option::as_ref))
                    .map(|(v, _)| v)
                    .unwrap_or_else(|| match fallback {
                        "white" => &shared.white_linear,
                        _ => &shared.black_srgb,
                    })
            };
            let mut sm3_inputs: Vec<Sm3BatchInput<'_>> = Vec::with_capacity(batches.len());
            for (gpu_idx, b) in batches.iter().enumerate() {
                let slot = b.key.material.and_then(|m| plan.slots.get(m as usize));
                // Keep Wave 8's two-sided foliage cutout path for `Menumap` masked shrubs
                // (`Foliage3TypeCombiner` / `MainMenuDeco` / `MainMenuDeadGrass`). Dynamic skies
                // (`Mati_Sky_Dynamic_INST`) now run directly on compiled SM3 `Mat_SkyTimeOfDay_Master`
                // with cooked per-axis `samplers_uv` (`AddressX = Wrap, AddressY = Clamp`) so
                // `Glacial_P` and `Menumap` both get exact compiled sky shading with zero V-wrap seam.
                if b.pass == Pass::Masked
                    && slot.is_some_and(|s| is_menumap_foliage_slot(&s.path))
                {
                    continue;
                }
                let (light_ok_b, shadow_ok_b) = b
                    .key
                    .lighting
                    .and_then(|l| lighting_ok.get(l as usize))
                    .copied()
                    .unwrap_or((false, false));
                let has_vertex_light = b
                    .key
                    .lighting
                    .and_then(|l| plan.lightings.get(l as usize))
                    .is_some_and(|ls| ls.samples.as_deref().is_some_and(|s| !s.is_empty()));
                let first_inst = plan
                    .batches
                    .get(b.plan_batch_index)
                    .and_then(|pb| pb.instances.first());
                let (light_mode, shadow_mode, lm_scale_0, lm_scale_1) = match first_inst {
                    Some(inst) => (
                        inst.light.mode,
                        inst.light.shadow,
                        inst.light.scales[0],
                        inst.light.scales[1],
                    ),
                    None => (
                        LightMode::None,
                        ShadowMode::None,
                        [1.0, 1.0, 1.0],
                        [1.0, 1.0, 1.0],
                    ),
                };
                let (lm0_view, lm1_view, shadow_view) = match b
                    .key
                    .lighting
                    .and_then(|l| pending_lightings.get(l as usize))
                {
                    Some(pl) => (
                        lm_view_for(pl.c0, "black"),
                        lm_view_for(pl.c1, "black"),
                        lm_view_for(pl.shadow, "white"),
                    ),
                    None => (
                        &shared.black_srgb,
                        &shared.black_srgb,
                        &shared.white_linear,
                    ),
                };
                let object_center_radius = match b.bounding_sphere {
                    Some((c, r)) => [c[0], c[1], c[2], r],
                    None => [0.0, 0.0, 0.0, 100.0],
                };
                let is_borealis = slot.is_some_and(|s| is_borealis_aurora_slot(&s.path));
                let slot_diffuse_path = slot
                    .and_then(|s| pick_from(&s.diffuse, &|_| true))
                    .map(|c| c.path.as_str());
                sm3_inputs.push(Sm3BatchInput {
                    batch_index: gpu_idx,
                    material_index: b.key.material,
                    slot,
                    pass: b.pass.to_sm3_pass(),
                    two_sided: b.key.two_sided,
                    mirrored: b.key.mirrored,
                    light_mode,
                    shadow_mode,
                    light_ok: light_ok_b,
                    shadow_ok: shadow_ok_b,
                    has_vertex_light,
                    lightmap_scale_0: lm_scale_0,
                    lightmap_scale_1: lm_scale_1,
                    object_center_radius,
                    is_borealis,
                    is_decal: b.is_decal,
                    lm0_view,
                    lm1_view,
                    shadow_view,
                    slot_diffuse_path,
                });
            }
            let fallbacks = Sm3FallbackViews {
                grey_srgb: &shared.grey,
                white_linear: &shared.white_linear,
                light_attenuation: &shared.white_linear,
                scene_color: &shared.grey,
                scene_depth: &shared.white_linear,
                repeat_sampler: &shared.sampler,
                clamp_sampler: &shared.clamp_sampler,
                samplers_uv: Some(&shared.samplers_uv),
            };
            let mut sm3_extra_views: DetMap<(String, bool), Option<wgpu::TextureView>> =
                DetMap::new();
            let mut sm3_cube_views: DetMap<(String, bool), Option<wgpu::TextureView>> =
                DetMap::new();
            let textures_cell = std::cell::RefCell::new(&mut *textures);
            let sm3_scene = Sm3RuntimeScene::build_with_cubes(
                device,
                queue,
                &shared.globals_layout,
                sm3_lib,
                plan.slots.len(),
                &sm3_inputs,
                &fallbacks,
                INSTANCE_BYTES,
                VERTEX_LIGHT_BYTES,
                DEPTH_FORMAT,
                FRONT_FACE,
                MIRRORED_FRONT_FACE,
                |path, srgb| {
                    let key = (path.to_string(), srgb);
                    if let Some(existing) = sm3_extra_views.get(&key) {
                        return existing.clone();
                    }
                    if let Some(Some(id)) = tex_key_to_id.get(&(path.to_string(), srgb, false))
                        && let Some(Some((v, _))) = finished_views.get(*id)
                    {
                        let cloned = Some(v.clone());
                        sm3_extra_views.insert(key, cloned.clone());
                        return cloned;
                    }
                    // Decode & upload any additional SM3-only cooked texture on demand.
                    let gpu_tex = (textures_cell.borrow_mut())(path).ok()?;
                    let (cached_tex, _) =
                        CachedGpuTexture::from_gpu_texture(gpu_tex, max_dimension, supports_bc)?;
                    let mut one_views: Vec<Option<(wgpu::TextureView, bool)>> = vec![None];
                    let mut one_batch = vec![PendingTextureUpload {
                        tex_id: 0,
                        tex: cached_tex,
                        srgb,
                        luma_as_alpha: false,
                        need_alpha_check: false,
                    }];
                    let mut dummy_upload = UploadStats::default();
                    flush_texture_batch(
                        device,
                        queue,
                        supports_bc,
                        max_buffer,
                        &mut one_batch,
                        &mut one_views,
                        &mut dummy_upload,
                    );
                    let view = one_views.into_iter().next().flatten().map(|(v, _)| v);
                    sm3_extra_views.insert(key, view.clone());
                    view
                },
                |cube_path, faces, srgb| {
                    let key = (cube_path.to_string(), srgb);
                    if let Some(existing) = sm3_cube_views.get(&key) {
                        return existing.clone();
                    }
                    let mut tex_fn = textures_cell.borrow_mut();
                    let view = upload_cube_texture(
                        device,
                        queue,
                        faces,
                        srgb,
                        max_dimension,
                        supports_bc,
                        *tex_fn,
                    );
                    sm3_cube_views.insert(key, view.clone());
                    view
                },
            );
            Some(sm3_scene)
        } else {
            None
        };
        drop(pending_lightings);
        drop(finished_views);
        let mut dynamic_instances: DetMap<ExportKey, Vec<DynamicInstanceSlot>> = DetMap::new();
        for (&export_key, refs) in &plan.dynamic_placements {
            let mut slots = Vec::with_capacity(refs.len());
            for r in refs {
                if let Some(&(base_offset, light_ok, shadow_ok)) = batch_upload_info.get(&r.batch)
                    && let Some(&template) = plan
                        .batches
                        .get(r.batch)
                        .and_then(|b| b.instances.get(r.instance))
                {
                    let byte_offset = base_offset + (r.instance as u64) * INSTANCE_BYTES;
                    let initially_hidden = is_zero_scaled_world(&template.world);
                    slots.push(DynamicInstanceSlot {
                        byte_offset,
                        light_ok,
                        shadow_ok,
                        saved_world: template.world,
                        saved_normal: template.normal,
                        visible: !initially_hidden,
                        initially_hidden,
                        visibility_dirty: false,
                        template,
                        gpu_batch: plan_to_gpu_batch.get(&r.batch).copied(),
                        instance_index: r.instance,
                    });
                }
            }
            if !slots.is_empty() {
                dynamic_instances.insert(export_key, slots);
            }
        }
        upload.instance_bytes = instance_data.len() as u64;
        fits("instances", upload.instance_bytes)?;

        // Check per-device pipeline cache and gather only missing variants to compile.
        let mut pipelines: DetMap<(Pass, bool, bool), wgpu::RenderPipeline> = DetMap::new();
        let mut missing_scene_keys = Vec::new();
        {
            let guard = shared.pipelines.lock().unwrap_or_else(|e| e.into_inner());
            for &k in &needed_scene_keys {
                if let Some(p) = guard.get(&k) {
                    pipelines.insert(k, p.clone());
                } else {
                    missing_scene_keys.push(k);
                }
            }
        }
        let mut depth_prepass_pipelines: DetMap<(bool, bool), wgpu::RenderPipeline> = DetMap::new();
        let mut missing_depth_keys = Vec::new();
        {
            let guard = shared
                .depth_prepass_pipelines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for &k in &needed_depth_keys {
                if let Some(p) = guard.get(&k) {
                    depth_prepass_pipelines.insert(k, p.clone());
                } else {
                    missing_depth_keys.push(k);
                }
            }
        }

        // Plan merged arena chunks for mesh vertices, mesh indices, and per-vertex light streams.
        let arena_limit = max_buffer.min(MESH_ARENA_CHUNK_BYTES);
        let (v_chunks, v_slices) = plan_arena_chunks(&mesh_v_lens, arena_limit);
        let (i_chunks, i_slices) = plan_arena_chunks(&mesh_i_lens, arena_limit);
        let (vl_chunks, vl_slices) = plan_arena_chunks(&vlight_lens, arena_limit);

        // Run parallel pipeline compilation CONCURRENTLY with parallel CPU arena packing for
        // mesh vertices, mesh indices, and per-vertex lightmap streams (deterministic order).
        let mut compiled_scene: Vec<((Pass, bool, bool), wgpu::RenderPipeline)> = Vec::new();
        let mut compiled_depth: Vec<((bool, bool), wgpu::RenderPipeline)> = Vec::new();
        let mut v_chunk_bytes: Vec<Vec<u8>> = Vec::new();
        let mut i_chunk_bytes: Vec<Vec<u8>> = Vec::new();
        let mut vl_chunk_bytes: Vec<Vec<u8>> = Vec::new();

        std::thread::scope(|scope| {
            let shared_ref = &shared;
            let meshes_ref = &plan.meshes;
            let lightings_ref = &plan.lightings;

            let v_handle = scope.spawn(|| {
                v_chunks
                    .iter()
                    .map(|c| {
                        pack_arena_chunk_parallel(c, |idx, dst| {
                            pack_mesh_vertices_into(&meshes_ref[idx], dst);
                        })
                    })
                    .collect::<Vec<_>>()
            });
            let i_handle = scope.spawn(|| {
                i_chunks
                    .iter()
                    .map(|c| {
                        pack_arena_chunk_parallel(c, |idx, dst| {
                            pack_mesh_indices_into(&meshes_ref[idx], dst);
                        })
                    })
                    .collect::<Vec<_>>()
            });
            let vl_handle = scope.spawn(|| {
                vl_chunks
                    .iter()
                    .map(|c| {
                        pack_arena_chunk_parallel(c, |idx, dst| {
                            let l = &lightings_ref[idx];
                            pack_vertex_light_stream_with_shadow_into(
                                l.samples.as_deref(),
                                l.override_colors.as_deref(),
                                l.shadow_1d.as_deref(),
                                dst,
                            );
                        })
                    })
                    .collect::<Vec<_>>()
            });

            let total_missing = missing_scene_keys.len() + missing_depth_keys.len();
            if total_missing >= 2 {
                let mut scene_handles = Vec::with_capacity(missing_scene_keys.len());
                for &(pass, two_sided, mirrored) in &missing_scene_keys {
                    scene_handles.push(scope.spawn(move || {
                        (
                            (pass, two_sided, mirrored),
                            shared_ref.build_scene_pipeline(pass, two_sided, mirrored),
                        )
                    }));
                }
                let mut depth_handles = Vec::with_capacity(missing_depth_keys.len());
                for &(two_sided, mirrored) in &missing_depth_keys {
                    depth_handles.push(scope.spawn(move || {
                        (
                            (two_sided, mirrored),
                            shared_ref.build_depth_prepass_pipeline(two_sided, mirrored),
                        )
                    }));
                }
                for h in scene_handles {
                    if let Ok(item) = h.join() {
                        compiled_scene.push(item);
                    }
                }
                for h in depth_handles {
                    if let Ok(item) = h.join() {
                        compiled_depth.push(item);
                    }
                }
            } else {
                for &(pass, two_sided, mirrored) in &missing_scene_keys {
                    compiled_scene.push((
                        (pass, two_sided, mirrored),
                        shared_ref.build_scene_pipeline(pass, two_sided, mirrored),
                    ));
                }
                for &(two_sided, mirrored) in &missing_depth_keys {
                    compiled_depth.push((
                        (two_sided, mirrored),
                        shared_ref.build_depth_prepass_pipeline(two_sided, mirrored),
                    ));
                }
            }

            v_chunk_bytes = v_handle.join().unwrap_or_default();
            i_chunk_bytes = i_handle.join().unwrap_or_default();
            vl_chunk_bytes = vl_handle.join().unwrap_or_default();
        });

        if !compiled_scene.is_empty() {
            let mut guard = shared.pipelines.lock().unwrap_or_else(|e| e.into_inner());
            for (k, p) in compiled_scene {
                guard.insert(k, p.clone());
                pipelines.insert(k, p);
            }
        }
        if !compiled_depth.is_empty() {
            let mut guard = shared
                .depth_prepass_pipelines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (k, p) in compiled_depth {
                guard.insert(k, p.clone());
                depth_prepass_pipelines.insert(k, p);
            }
        }

        // Upload merged vertex, index, vertex-light, zero-light, and instance buffers (typically
        // 5 GPU buffers total instead of ~1,500 individual `create_buffer_init` calls).
        let mut vertex_arenas: Vec<wgpu::Buffer> = v_chunk_bytes
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh vertex arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::VERTEX,
                })
            })
            .collect();
        if vertex_arenas.is_empty() && !plan.meshes.is_empty() {
            vertex_arenas.push(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("empty vertex arena"),
                contents: &[0u8; 16],
                usage: wgpu::BufferUsages::VERTEX,
            }));
        }
        let mut index_arenas: Vec<wgpu::Buffer> = i_chunk_bytes
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh index arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::INDEX,
                })
            })
            .collect();
        if index_arenas.is_empty() && !plan.meshes.is_empty() {
            index_arenas.push(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("empty index arena"),
                contents: &[0u8; 16],
                usage: wgpu::BufferUsages::INDEX,
            }));
        }
        let meshes: Vec<GpuMesh> = v_slices
            .into_iter()
            .zip(i_slices)
            .map(|(vertices, indices)| GpuMesh { vertices, indices })
            .collect();

        let vertex_light_arenas: Vec<wgpu::Buffer> = vl_chunk_bytes
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("vertex light arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::VERTEX,
                })
            })
            .collect();
        let vertex_lights: Vec<Option<ArenaSlice>> = vl_slices
            .into_iter()
            .map(|slice| (!slice.range.is_empty()).then_some(slice))
            .collect();

        let mut zero_data = vec![0u8; zero_bytes as usize];
        for dst in zero_data.chunks_exact_mut(VERTEX_LIGHT_BYTES as usize) {
            dst[8..12].copy_from_slice(&[255, 255, 255, 255]);
        }
        let zero_light = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("no vertex light"),
            contents: &zero_data,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let instances = (!instance_data.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("instances"),
                contents: &instance_data,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            })
        });

        let postprocess = PostProcessPass::new(device, queue, format)?;

        Ok(SceneRenderer {
            format,
            shared_resources: shared.clone(),
            pipelines,
            depth_prepass_pipelines,
            globals,
            lights_buffer,
            shadow_globals,
            shadow_globals_group,
            _shadow_depth_texture: shadow_depth_texture,
            shadow_depth_view,
            shadow_map_dim,
            shadow_strength: DEFAULT_DIRECTIONAL_SHADOW_STRENGTH,
            debug_pass_mode: DebugPassMode::Final,
            decals_enabled: true,
            terrain_shadow_bound: false,
            terrain_sm3_bound: false,
            has_borealis_mesh,
            edge_apply_world_uniform,
            edge_apply_fg_uniform,
            height_fog_uniform,
            light_attenuation_uniform,
            light_attenuation_target: None,
            scene_copy_uniform,
            scene_copy_targets: None,
            cached_encode_bgs: None,
            cached_vm_edge_bg: None,
            encode_bind_group_rebuilds: 0,
            live_overrides: LiveRenderOverrides::default(),
            dynamic_light_count: AtomicUsize::new(0),
            light_cache: Mutex::new(DynamicLightCache::new(DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS)),
            dynamic_light_cull_distance_uu: DEFAULT_DYNAMIC_LIGHT_CULL_DISTANCE_UU,
            detail_cull_min_dist_uu: DEFAULT_DETAIL_CULL_MIN_DIST_UU,
            detail_cull_tan_threshold: DEFAULT_DETAIL_CULL_TAN_THRESHOLD,
            shadow_opaque_scratch: Vec::new(),
            shadow_masked_scratch: Vec::new(),
            sky_visible_scratch: Vec::new(),
            opaque_visible_scratch: Vec::new(),
            masked_visible_scratch: Vec::new(),
            blended_scratch: Vec::new(),
            sm3_light_spheres_scratch: Vec::new(),
            globals_group,
            lighting,
            sky_time_of_day: None,
            material_groups,
            default_group,
            lighting_groups,
            lighting_slot_group,
            default_lighting: shared.default_lighting.clone(),
            vertex_light_arenas,
            vertex_lights,
            zero_light,
            vertex_arenas,
            index_arenas,
            meshes,
            instances,
            dynamic_instances,
            actor_visibility_keys: DetMap::new(),
            dirty_visibility_keys: Vec::new(),
            visibility_write_scratch: Vec::with_capacity(INSTANCE_BYTES as usize),
            batches,
            terrain: None,
            bsp: None,
            postprocess,
            pending_vm_depth: None,
            last_depth_prepass_draws: 0,
            last_visible_draws: 0,
            last_culled_draws: 0,
            last_visible_blended: 0,
            last_culled_blended: 0,
            last_state_binds: StateBindStats::default(),
            sm3_library,
            sm3_runtime,
            sm3_shaders_enabled,
            last_sm3_frame_uniforms: None,
            upload,
        })
    }

    /// Enables or disables live runtime SM3->WGSL material shader execution when an
    /// [`Sm3RuntimeScene`] or [`TerrainRenderer`] SM3 runtime was bound (`OPENWILLOW_SM3_SHADERS`).
    pub fn set_sm3_shaders_enabled(&mut self, enabled: bool) {
        self.sm3_shaders_enabled = enabled;
        if let Some(terrain) = self.terrain.as_mut() {
            terrain.set_sm3_shaders_enabled(enabled);
        }
    }

    /// Returns whether live runtime SM3->WGSL material shaders are actively executing.
    pub fn sm3_shaders_enabled(&self) -> bool {
        self.sm3_shaders_enabled && self.sm3_runtime.is_some()
    }

    /// Returns binding statistics for the active runtime SM3->WGSL scene, if loaded.
    pub fn sm3_runtime_stats(&self) -> Option<&Sm3BindStats> {
        self.sm3_runtime.as_ref().map(|r| &r.stats)
    }

    /// Returns terrain SM3->WGSL binding statistics when terrain is attached and bound.
    pub fn terrain_sm3_runtime_stats(&self) -> Option<&Sm3TerrainBindStats> {
        self.terrain
            .as_ref()
            .and_then(TerrainRenderer::sm3_runtime_stats)
    }

    /// Returns the dimensions of the active opaque `SceneColorCopy` / `SceneDepthCopy` targets,
    /// if allocated.
    pub fn scene_copy_target_size(&self) -> Option<(u32, u32)> {
        self.scene_copy_targets.as_ref().map(|t| t.size)
    }

    /// Returns the shared `Globals` bind group layout (`@group(2)` for SM3 vertex adapters,
    /// including [`Sm3SkinnedRuntime`]).
    pub fn globals_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.shared_resources.globals_layout
    }

    /// Returns the scene's per-frame `Globals` bind group (`@group(2)` for [`Sm3SkinnedRuntime`]).
    pub fn globals_bind_group(&self) -> &wgpu::BindGroup {
        &self.globals_group
    }

    /// Returns the session [`Sm3ShaderLibrary`] loaded by this renderer, if available.
    pub fn sm3_shader_library(&self) -> Option<&Arc<Sm3ShaderLibrary>> {
        self.sm3_library.as_ref()
    }

    /// Returns the most recent [`Sm3FrameUniforms`] computed for this renderer's last frame.
    pub fn last_sm3_frame_uniforms(&self) -> Option<&Sm3FrameUniforms> {
        self.last_sm3_frame_uniforms.as_ref()
    }

    /// Binds live `FTerrainVertexFactory` SM3->WGSL shaders onto the currently attached
    /// [`TerrainRenderer`] using explicit per-`(mesh, layer)` [`crate::draw::Sm3MaterialData`]
    /// and a texture resolver (`UNVERIFIED` against live `Borderlands2.exe`).
    pub fn bind_terrain_sm3<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer_sm3_data: Option<&[Vec<Option<crate::draw::Sm3MaterialData>>]>,
        resolve_tex_view: F,
    ) -> Option<Sm3TerrainBindStats>
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let lib = self.sm3_library.as_ref()?;
        let terrain = self.terrain.as_mut()?;
        let la_view = self
            .light_attenuation_target
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.view);
        let sc_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.grey, |t| &t.color_view);
        let sd_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.depth_view);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &self.shared_resources.grey,
            white_linear: &self.shared_resources.white_linear,
            light_attenuation: la_view,
            scene_color: sc_view,
            scene_depth: sd_view,
            repeat_sampler: &self.shared_resources.sampler,
            clamp_sampler: &self.shared_resources.clamp_sampler,
            samplers_uv: Some(&self.shared_resources.samplers_uv),
        };
        let stats = terrain.bind_sm3_shaders(
            device,
            queue,
            lib,
            layer_sm3_data,
            &fallbacks,
            resolve_tex_view,
        );
        terrain.set_sm3_shaders_enabled(self.sm3_shaders_enabled);
        self.terrain_sm3_bound = true;
        Some(stats)
    }

    /// Builds an [`Sm3SkinnedRuntime`] sharing this `SceneRenderer`'s `Globals` layout,
    /// `LightAttenuationTexture`, `SceneColorCopy`, and `SceneDepthCopy` targets (`UNVERIFIED`).
    pub fn build_sm3_skinned_runtime<'a, F>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sections: &[Sm3SkinnedSectionInput<'a>],
        resolve_tex_view: F,
    ) -> Option<Sm3SkinnedRuntime>
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let lib = self.sm3_library.as_ref()?;
        let la_view = self
            .light_attenuation_target
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.view);
        let sc_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.grey, |t| &t.color_view);
        let sd_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.depth_view);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &self.shared_resources.grey,
            white_linear: &self.shared_resources.white_linear,
            light_attenuation: la_view,
            scene_color: sc_view,
            scene_depth: sd_view,
            repeat_sampler: &self.shared_resources.sampler,
            clamp_sampler: &self.shared_resources.clamp_sampler,
            samplers_uv: Some(&self.shared_resources.samplers_uv),
        };
        Some(Sm3SkinnedRuntime::build(
            device,
            queue,
            &self.shared_resources.globals_layout,
            lib,
            SCENE_HDR_FORMAT,
            DEPTH_FORMAT,
            FRONT_FACE,
            sections,
            &fallbacks,
            resolve_tex_view,
        ))
    }

    /// Rebinds this `SceneRenderer`'s active viewport targets (`LightAttenuationTexture`,
    /// `SceneColorCopy`, `SceneDepthCopy`) onto an external [`Sm3SkinnedRuntime`].
    pub fn rebind_sm3_skinned_targets(
        &self,
        device: &wgpu::Device,
        skinned: &mut Sm3SkinnedRuntime,
    ) -> bool {
        let views = Sm3ViewportViews {
            light_attenuation: self
                .light_attenuation_target
                .as_ref()
                .map_or(&self.shared_resources.white_linear, |t| &t.view),
            scene_color: self
                .scene_copy_targets
                .as_ref()
                .map_or(&self.shared_resources.grey, |t| &t.color_view),
            scene_depth: self
                .scene_copy_targets
                .as_ref()
                .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
        };
        skinned.rebind_viewport_targets(
            device,
            &views,
            &self.shared_resources.sampler,
            &self.shared_resources.clamp_sampler,
        )
    }

    /// Reads back the current screen-space `LightAttenuationTexture` (`Rgba8Unorm`) as raw
    /// `(width, height, rgba_bytes)`, if allocated.
    pub fn readback_light_attenuation_rgba(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let target = self.light_attenuation_target.as_ref()?;
        let (width, height) = target.size;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let bpr = (width * 4).div_ceil(align) * align;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light attenuation readback"),
            size: u64::from(bpr) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("light attenuation readback"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target._texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().ok()?.ok()?;
        let mapped = slice.get_mapped_range().ok()?;
        let row_bytes = (width as usize) * 4;
        let mut out = Vec::with_capacity(row_bytes * (height as usize));
        for y in 0..(height as usize) {
            let start = y * (bpr as usize);
            out.extend_from_slice(&mapped[start..start + row_bytes]);
        }
        drop(mapped);
        staging.unmap();
        Some((width, height, out))
    }

    /// Colour attachment format used by the offscreen world scene render pass (`Rgba16Float` HDR).
    /// External renderers drawn inside [`SceneRenderer::encode_with`] (`TerrainRenderer`, `BspRenderer`,
    /// `PawnLayer`, `VfxRenderer`) must create their pipelines for this format.
    pub fn scene_color_format(&self) -> wgpu::TextureFormat {
        SCENE_HDR_FORMAT
    }

    /// Enables HDR post-processing (multi-pass bloom, reverse-Z SSAO, filmic tone mapping, and BL2 colour
    /// grading / optional 256x16 LUT) using `settings` and optional decoded `lut`.
    pub fn set_post_process(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        settings: PostProcessSettings,
        lut: Option<&TextureAsset>,
    ) {
        let sanitized = settings.sanitized();
        if let Some(rim) = sanitized.rim_shader_color {
            self.lighting = self.lighting.with_rim_color(Some(rim));
        }
        self.postprocess.config_mut().settings = sanitized;
        self.postprocess.config_mut().hdr_enabled = true;
        self.postprocess.set_lut(device, queue, lut);
    }

    /// Updates the active scene directional/sky/fog [`Lighting`] uploaded on subsequent frames
    /// (zero GPU allocation; used by live Pandora Day/Night Matinee progression in `PlayDrawer`;
    /// lane PERF-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live progression).
    pub fn set_lighting(&mut self, lighting: Lighting) {
        self.lighting = lighting;
    }

    /// Sets live visual tuning overrides for `--live-tune` without mutating the base scene
    /// [`Lighting`] (clearing any `Option` field restores the cooked/derived scene value;
    /// **UNVERIFIED**).
    pub fn set_live_render_overrides(&mut self, overrides: LiveRenderOverrides) {
        self.live_overrides = overrides;
    }

    /// Returns the currently active [`LiveRenderOverrides`].
    pub fn live_render_overrides(&self) -> &LiveRenderOverrides {
        &self.live_overrides
    }

    /// Sets the default directional sun shadow strength (`0.0` disables the directional shadow
    /// pass cleanly, `1.0` full modulation; overridden when `live_overrides.shadow_strength` is
    /// `Some`; **UNVERIFIED**).
    pub fn set_shadow_strength(&mut self, strength: f32) {
        self.shadow_strength = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            DEFAULT_DIRECTIONAL_SHADOW_STRENGTH
        };
    }

    /// Sets the pass-isolation [`DebugPassMode`] for 1:1 comparison against `ORACLE-LIVE-3`
    /// captures (default [`DebugPassMode::Final`]).
    pub fn set_debug_pass_mode(&mut self, mode: DebugPassMode) {
        self.debug_pass_mode = mode;
    }

    /// Returns the currently active [`DebugPassMode`].
    pub fn debug_pass_mode(&self) -> DebugPassMode {
        self.debug_pass_mode
    }

    /// Enables or disables rendering of projected `DecalActor` / `DecalComponent` batches
    /// (default `true`; set `false` for `ORACLE-LIVE-3` `ref_05_nodecals` isolation).
    pub fn set_decals_enabled(&mut self, enabled: bool) {
        self.decals_enabled = enabled;
    }

    /// Returns whether projected decal batches are currently enabled.
    pub fn decals_enabled(&self) -> bool {
        self.decals_enabled
    }

    /// Returns the built-in scene WGSL shader source (useful as a template for `--live-tune`
    /// shader hot-reload via [`SceneRenderer::reload_scene_shader_wgsl`]).
    pub fn default_scene_shader_wgsl() -> &'static str {
        SHADER
    }

    /// Validates and compiles a replacement scene WGSL shader module and rebuilds all active scene
    /// and depth-prepass pipelines using `wgpu::ErrorFilter::Validation`.
    ///
    /// On any WGSL syntax, type, or pipeline layout validation error, returns `Err(message)` while
    /// keeping the previous working pipelines 100% intact (never panics; **UNVERIFIED**).
    pub fn reload_scene_shader_wgsl(
        &mut self,
        device: &wgpu::Device,
        wgsl_source: &str,
    ) -> Result<(), String> {
        if wgsl_source.trim().is_empty() {
            return Err("scene WGSL shader source is empty".into());
        }
        let shader_internal_scope = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let shader_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene shader hot-reload"),
            source: wgpu::ShaderSource::Wgsl(wgsl_source.into()),
        });
        let val_err = crate::executor::block_on(shader_scope.pop());
        let int_err = crate::executor::block_on(shader_internal_scope.pop());
        if let Some(err) = val_err.or(int_err) {
            return Err(format!("WGSL validation error: {err}"));
        }

        let pipe_internal_scope = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let pipe_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut new_pipelines: DetMap<(Pass, bool, bool), wgpu::RenderPipeline> = DetMap::new();
        for &(pass, two_sided, mirrored) in self.pipelines.keys() {
            let p = self.shared_resources.build_scene_pipeline_with_module(
                device,
                &module,
                pass,
                two_sided,
                mirrored,
            );
            new_pipelines.insert((pass, two_sided, mirrored), p);
        }
        let mut new_depth_pipelines: DetMap<(bool, bool), wgpu::RenderPipeline> = DetMap::new();
        for &(two_sided, mirrored) in self.depth_prepass_pipelines.keys() {
            let p = self
                .shared_resources
                .build_depth_prepass_pipeline_with_module(device, &module, two_sided, mirrored);
            new_depth_pipelines.insert((two_sided, mirrored), p);
        }
        let pipe_val_err = crate::executor::block_on(pipe_scope.pop());
        let pipe_int_err = crate::executor::block_on(pipe_internal_scope.pop());
        if let Some(err) = pipe_val_err.or(pipe_int_err) {
            return Err(format!("pipeline validation error: {err}"));
        }

        self.pipelines = new_pipelines;
        self.depth_prepass_pipelines = new_depth_pipelines;
        Ok(())
    }

    /// Computes `(effective_lighting, shadow_strength, shadow_bias, sky_tint_rgb)` by layering
    /// [`LiveRenderOverrides`] over `self.lighting` on the stack (zero heap allocations).
    /// Returns the effective HDR world lighting for unlightmapped world props (loot containers and
    /// 3D world pickups) so they share the exact cooked `raw_sky`, HDR `exposure = 1.0`,
    /// `--live-tune` overrides, and unfogged opaque pass (when fullscreen `HeightFog` Pass 4 runs)
    /// used by static world geometry, terrain, and BSP (**UNVERIFIED**).
    pub fn world_prop_lighting(&self) -> Lighting {
        let (mut eff_lighting, _, _, _) = self.effective_frame_lighting();
        if self.hdr_post_process()
            && let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
        {
            eff_lighting.exposure = 1.0;
            eff_lighting.sky_upper = raw_u;
            eff_lighting.sky_lower = raw_l;
        }
        let pass_mode = self.debug_pass_mode;
        let run_fog = matches!(
            pass_mode,
            DebugPassMode::Final | DebugPassMode::NoOutline | DebugPassMode::NoPost
        );
        let has_active_fog = run_fog
            && (eff_lighting.fog.max_opacity > 0.0
                || eff_lighting
                    .fog
                    .secondary
                    .is_some_and(|l2| l2.max_opacity > 0.0));
        if self.hdr_post_process() && has_active_fog {
            let mut unfogged = eff_lighting.with_fog(FogParams::disabled());
            if let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky {
                unfogged.sky_upper = raw_u;
                unfogged.sky_lower = raw_l;
            }
            unfogged
        } else {
            eff_lighting
        }
    }

    /// Computes the exact directional sun shadow matrix and `[strength, bias, inv_dim, active]`
    /// parameters for this frame so external world layers (loot containers, world pickups) sample
    /// the identical shadow projection rendered by [`Self::encode_with_backdrop_and_viewmodel_depth`].
    pub fn frame_directional_shadow(
        &self,
        view_proj: &Mat4,
        eye: [f32; 3],
        size: (u32, u32),
    ) -> (Mat4, [f32; 4]) {
        let (mut eff_lighting, raw_shadow_strength, shadow_bias, _) =
            self.effective_frame_lighting();
        if self.hdr_post_process()
            && let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
        {
            eff_lighting.exposure = 1.0;
            eff_lighting.sky_upper = raw_u;
            eff_lighting.sky_lower = raw_l;
        }
        let run_dshadow = self.debug_pass_mode != DebugPassMode::NoDShadowNoFogNoPost;
        let shadow_strength = if run_dshadow { raw_shadow_strength } else { 0.0 };
        let cam_orient = extract_camera_orientation(view_proj, eye);
        let cam_fwd = cam_orient.map_or([1.0, 0.0, 0.0], |c| c.forward);
        let sun_peak = eff_lighting
            .sun[0]
            .max(eff_lighting.sun[1])
            .max(eff_lighting.sun[2]);
        let shadow_vp_opt = if shadow_strength > 0.0
            && sun_peak.is_finite()
            && sun_peak > 1e-4
            && self.instances.is_some()
            && size.0 > 0
            && size.1 > 0
        {
            compute_directional_shadow_vp(
                eff_lighting.sun_direction,
                eye,
                cam_fwd,
                self.shadow_map_dim,
            )
        } else {
            None
        };
        let shadow_active = shadow_vp_opt.is_some();
        let shadow_vp = shadow_vp_opt.unwrap_or(Mat4::IDENTITY);
        let shadow_params = [
            shadow_strength,
            shadow_bias,
            1.0 / (self.shadow_map_dim as f32),
            if shadow_active { 1.0 } else { 0.0 },
        ];
        (shadow_vp, shadow_params)
    }

    /// Borrowed view of the directional sun shadow depth map rendered each frame.
    pub fn directional_shadow_view(&self) -> &wgpu::TextureView {
        &self.shadow_depth_view
    }

    /// Borrowed comparison sampler paired with [`Self::directional_shadow_view`].
    pub fn directional_shadow_sampler(&self) -> &wgpu::Sampler {
        &self.shared_resources.shadow_sampler
    }

    fn effective_frame_lighting(&self) -> (Lighting, f32, f32, Option<[f32; 3]>) {
        let mut lit = self.lighting;
        let ov = &self.live_overrides;
        if let Some(dir) = ov.sun_direction
            && dir.iter().all(|v| v.is_finite())
        {
            let len_sq = f64::from(dir[0]) * f64::from(dir[0])
                + f64::from(dir[1]) * f64::from(dir[1])
                + f64::from(dir[2]) * f64::from(dir[2]);
            if len_sq.is_finite() && len_sq > 1e-10 {
                let inv = 1.0 / sqrt_f64(len_sq);
                lit.sun_direction = [
                    (f64::from(dir[0]) * inv) as f32,
                    (f64::from(dir[1]) * inv) as f32,
                    (f64::from(dir[2]) * inv) as f32,
                ];
            }
        }
        if let Some(col) = ov.sun_color_rgb
            && col.iter().all(|v| v.is_finite() && *v >= 0.0)
        {
            let base_peak = lit.sun[0].max(lit.sun[1]).max(lit.sun[2]);
            let mag = if base_peak.is_finite() && base_peak > 1e-4 { base_peak } else { 1.0 };
            lit.sun = [col[0] * mag, col[1] * mag, col[2] * mag];
        }
        if let Some(scale) = ov.sun_intensity_scale
            && scale.is_finite()
            && scale >= 0.0
        {
            let s = scale.clamp(0.0, 20.0);
            lit.sun = [lit.sun[0] * s, lit.sun[1] * s, lit.sun[2] * s];
        }
        if let Some(scale) = ov.fog_density_scale
            && scale.is_finite()
            && scale >= 0.0
        {
            let s = scale.clamp(0.0, 20.0);
            if s <= 0.0 {
                lit.fog.max_opacity = 0.0;
                lit.fog.density = 0.0;
                if let Some(sec) = lit.fog.secondary.as_mut() {
                    sec.max_opacity = 0.0;
                    sec.density = 0.0;
                }
            } else {
                lit.fog.density = (lit.fog.density * s).clamp(0.0, 0.05);
                if let Some(sec) = lit.fog.secondary.as_mut() {
                    sec.density = (sec.density * s).clamp(0.0, 0.05);
                }
            }
        }
        if let Some(fc) = ov.fog_color_rgb
            && fc.iter().all(|v| v.is_finite() && *v >= 0.0)
        {
            lit.fog.color = fc;
            if let Some(sec) = lit.fog.secondary.as_mut() {
                sec.color = fc;
            }
        }
        if let Some(a) = ov.aurora_intensity
            && a.is_finite()
        {
            lit.fog.aurora_intensity = a.clamp(0.0, 2.0);
        }
        if let Some(st) = ov.star_visibility
            && st.is_finite()
        {
            lit.fog.star_visibility = st.clamp(0.0, 2.0);
        }
        if let Some(cb) = ov.cloud_brightness
            && cb.is_finite()
            && cb >= 0.0
        {
            lit.fog.cloud_brightness = cb.clamp(0.0, 4.0);
        }
        let shadow_strength = ov
            .shadow_strength
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(self.shadow_strength);
        let shadow_bias = ov
            .shadow_bias
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 0.05))
            .unwrap_or(DEFAULT_DIRECTIONAL_SHADOW_BIAS);
        let sky_tint = ov
            .sky_tint_rgb
            .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0));
        (lit, shadow_strength, shadow_bias, sky_tint)
    }

    /// Sets an optional live sky `Time_of_Day` override (`0.0..SKY_TIME_AXIS`, zero GPU allocation)
    /// that drives the sky dome strip column (`material.sky.x` / `globals.fog2_extra.z`) on subsequent
    /// frames (`None` restores the cooked `SkyInputs::time_of_day`; **UNVERIFIED**).
    pub fn set_sky_time_of_day(&mut self, time_of_day: Option<f32>) {
        self.sky_time_of_day = time_of_day.filter(|t| t.is_finite());
    }

    /// Returns the active live sky `Time_of_Day` override, if any.
    pub fn sky_time_of_day(&self) -> Option<f32> {
        self.sky_time_of_day.or_else(|| self.lighting.sky_time_of_day())
    }

    /// Enables or disables HDR post-processing (bloom, reverse-Z SSAO, filmic tone mapping, grading).
    /// When disabled, the HDR scene pass resolves linearly into `target` (preserving comic ink if enabled).
    pub fn set_hdr_post_process(&mut self, enabled: bool) {
        self.postprocess.config_mut().hdr_enabled = enabled;
    }

    /// Whether HDR post-processing (bloom, SSAO, filmic tone map, colour grading) is active.
    pub fn hdr_post_process(&self) -> bool {
        self.postprocess.config().hdr_enabled
    }

    /// Read-only access to the underlying [`PostProcessPass`].
    pub fn post_process(&self) -> &PostProcessPass {
        &self.postprocess
    }

    /// Mutable access to the underlying [`PostProcessPass`].
    pub fn post_process_mut(&mut self) -> &mut PostProcessPass {
        &mut self.postprocess
    }

    /// Number of dynamic-capable placements tracked for live GPU transform updates.
    pub fn dynamic_placement_count(&self) -> usize {
        self.dynamic_instances.len()
    }

    /// Updates the GPU world and normal matrices for every uploaded section instance of dynamic placement `key`
    /// via targeted `queue.write_buffer` writes with zero GPU buffer reallocation.
    ///
    /// Returns the number of uploaded section instances updated (`0` if `key` is unknown or `world_matrix`
    /// contains non-finite values).
    pub fn update_placement_transform(
        &mut self,
        queue: &wgpu::Queue,
        key: &ExportKey,
        world_matrix: [[f32; 4]; 4],
    ) -> usize {
        if !world_matrix.iter().flatten().all(|v| v.is_finite()) {
            return 0;
        }
        let Some(buffer) = self.instances.as_ref() else {
            return 0;
        };
        let Some(slots) = self.dynamic_instances.get_mut(key) else {
            return 0;
        };
        let normal = normal_matrix_from_cols(&world_matrix);
        let origin = [world_matrix[3][0], world_matrix[3][1], world_matrix[3][2]];
        let mut bytes = Vec::with_capacity(INSTANCE_BYTES as usize);
        let mut updated = 0usize;
        for slot in slots.iter_mut() {
            slot.saved_world = Mat4 { cols: world_matrix };
            slot.saved_normal = normal;
            if slot.visible {
                slot.template.world = slot.saved_world;
                slot.template.normal = slot.saved_normal;
            } else {
                slot.template.world = zero_scaled_world_at(&slot.saved_world);
                slot.template.normal = [[0.0; 3]; 3];
            }
            slot.visibility_dirty = false;
            bytes.clear();
            instance_bytes(&slot.template, slot.light_ok, slot.shadow_ok, &mut bytes);
            debug_assert_eq!(bytes.len(), INSTANCE_BYTES as usize);
            queue.write_buffer(buffer, slot.byte_offset, &bytes);
            if let Some(batch_idx) = slot.gpu_batch
                && let Some(batch) = self.batches.get_mut(batch_idx)
            {
                // Mark the mutated batch (and blended instance) uncullable so moving doors and loot
                // containers are never falsely culled by stale initial bounds.
                batch.bounds = None;
                batch.bounding_sphere = None;
                if let Some(o) = batch.origins.get_mut(slot.instance_index) {
                    *o = origin;
                }
                if let Some(ib) = batch.instance_bounds.get_mut(slot.instance_index) {
                    *ib = None;
                }
                if let Some(is) = batch.instance_spheres.get_mut(slot.instance_index) {
                    *is = None;
                }
            }
            updated += 1;
        }
        updated
    }

    fn bind_actor_visibility_alias(&mut self, alias: String, key: ExportKey) {
        let normalized = alias.to_ascii_lowercase();
        let keys = self.actor_visibility_keys.entry(normalized).or_default();
        if !keys.contains(&key) {
            keys.push(key);
        }
    }

    fn apply_slot_visibility_state(&mut self, key: ExportKey, visible: bool) -> bool {
        let Some(slots) = self.dynamic_instances.get_mut(&key) else {
            return false;
        };
        let mut any_changed = false;
        for slot in slots.iter_mut() {
            if slot.visible != visible {
                slot.visible = visible;
                slot.visibility_dirty = true;
                any_changed = true;
            }
        }
        if any_changed && !self.dirty_visibility_keys.contains(&key) {
            self.dirty_visibility_keys.push(key);
        }
        true
    }

    /// Registers a dynamic placement `key` under `actor_path` for O(1) visibility toggling via
    /// [`Self::set_actor_visibility`], applying `initially_hidden` without allocating GPU buffers.
    ///
    /// Returns `false` if `key` is not tracked in `dynamic_instances`.
    pub fn register_dynamic_actor(
        &mut self,
        actor_path: impl Into<String>,
        key: ExportKey,
        initially_hidden: bool,
    ) -> bool {
        let Some(slots) = self.dynamic_instances.get_mut(&key) else {
            return false;
        };
        let want_visible = !initially_hidden;
        let mut any_changed = false;
        for slot in slots.iter_mut() {
            slot.initially_hidden = initially_hidden;
            if slot.visible != want_visible {
                slot.visible = want_visible;
                slot.visibility_dirty = true;
                any_changed = true;
            }
        }
        if any_changed && !self.dirty_visibility_keys.contains(&key) {
            self.dirty_visibility_keys.push(key);
        }
        self.bind_actor_visibility_alias(actor_path.into(), key);
        true
    }

    /// Like [`Self::register_dynamic_actor`], also recording the unhidden `world_matrix` so
    /// placements that entered `DrawPlan` zero-scaled (actor-level `bHidden = true` `InterpActor`s
    /// such as `InterpActor_30`) unhide cleanly to their authored world pose.
    pub fn register_dynamic_actor_with_transform(
        &mut self,
        actor_path: impl Into<String>,
        key: ExportKey,
        world_matrix: [[f32; 4]; 4],
        initially_hidden: bool,
    ) -> bool {
        if !world_matrix.iter().flatten().all(|v| v.is_finite()) {
            return false;
        }
        let Some(slots) = self.dynamic_instances.get_mut(&key) else {
            return false;
        };
        let saved_world = Mat4 { cols: world_matrix };
        let saved_normal = normal_matrix_from_cols(&world_matrix);
        let want_visible = !initially_hidden;
        let mut any_changed = false;
        for slot in slots.iter_mut() {
            slot.saved_world = saved_world;
            slot.saved_normal = saved_normal;
            slot.initially_hidden = initially_hidden;
            if slot.visible != want_visible {
                slot.visible = want_visible;
                slot.visibility_dirty = true;
                any_changed = true;
            }
        }
        if any_changed && !self.dirty_visibility_keys.contains(&key) {
            self.dirty_visibility_keys.push(key);
        }
        self.bind_actor_visibility_alias(actor_path.into(), key);
        true
    }

    /// Registers all dynamic-capable placements from `scene` that exist in this renderer's
    /// `dynamic_instances` map for O(1) [`Self::set_actor_visibility`] lookups:
    /// - full component path (`p.path`, e.g. `TheWorld.PersistentLevel.InterpActor_30.StaticMeshComponent_...`),
    /// - parent actor path (`TheWorld.PersistentLevel.InterpActor_30`), and
    /// - unique short actor name (`InterpActor_30`, `SnowClump1`, `SnowClump2`) when unambiguous.
    ///
    /// Restores the authored unhidden world transform from `crate::draw::world_affine(&p.pose)`
    /// for actor-level `bHidden = true` placements and sets `initially_hidden = p.is_hidden()`.
    /// Returns the number of dynamic placements registered.
    pub fn register_dynamic_actors_from_scene(&mut self, scene: &crate::scene::Scene) -> usize {
        // Track distinct lowercased `actor_path`s per lowercased `short_name`:
        // `Some(first_actor_path_lower)` = unique actor (even with multiple components),
        // `None` = ambiguous across >= 2 distinct actors (do not bind short-name alias).
        let mut short_name_owner: DetMap<String, Option<String>> = DetMap::new();
        let mut entries: Vec<(
            ExportKey,
            String,
            Option<String>,
            Option<String>,
            Option<[[f32; 4]; 4]>,
            bool,
        )> = Vec::new();
        for (key, p) in scene.placements.iter() {
            if !self.dynamic_instances.contains_key(key) {
                continue;
            }
            let key = *key;
            let actor_path = p.path.rsplit_once('.').map(|(parent, _)| parent.to_string());
            let short_name = actor_path
                .as_deref()
                .and_then(|ap| ap.rsplit('.').next())
                .map(str::to_string);
            if let (Some(ap), Some(sn)) = (actor_path.as_deref(), short_name.as_deref()) {
                let sn_lower = sn.to_ascii_lowercase();
                let ap_lower = ap.to_ascii_lowercase();
                match short_name_owner.get_mut(&sn_lower) {
                    None => {
                        short_name_owner.insert(sn_lower, Some(ap_lower));
                    }
                    Some(slot @ Some(_)) => {
                        if slot.as_deref() != Some(ap_lower.as_str()) {
                            *slot = None;
                        }
                    }
                    Some(None) => {}
                }
            }
            let world_cols = crate::draw::world_affine(&p.pose)
                .map(|aff| crate::draw::Instance::new(&aff).world.cols);
            entries.push((key, p.path.clone(), actor_path, short_name, world_cols, p.is_hidden()));
        }
        let mut registered = 0usize;
        for (key, full_path, actor_path, short_name, world_cols, initially_hidden) in entries {
            let ok = match world_cols {
                Some(cols) => {
                    self.register_dynamic_actor_with_transform(full_path, key, cols, initially_hidden)
                }
                None => self.register_dynamic_actor(full_path, key, initially_hidden),
            };
            if ok {
                if let Some(ap) = actor_path {
                    self.bind_actor_visibility_alias(ap, key);
                }
                if let Some(sn) = short_name
                    && short_name_owner
                        .get(&sn.to_ascii_lowercase())
                        .is_some_and(Option::is_some)
                {
                    self.bind_actor_visibility_alias(sn, key);
                }
                registered += 1;
            }
        }
        registered
    }

    /// Toggles visibility of a registered dynamic actor (`actor_path`, ASCII case-insensitive) in
    /// O(1) with zero per-frame heap allocations for paths up to 256 bytes. Changes are flushed
    /// cleanly to the GPU instance buffer at the start of the next `encode*` pass with zero
    /// bind-group rebuilds.
    ///
    /// Returns `true` if `actor_path` resolved to at least one dynamic placement, or `false` if
    /// unknown (safe no-op).
    pub fn set_actor_visibility(&mut self, actor_path: &str, visible: bool) -> bool {
        with_ascii_lowercase_key(actor_path, |lower| {
            let Some(keys) = self.actor_visibility_keys.get(lower) else {
                return false;
            };
            let n = keys.len();
            if n == 0 {
                return false;
            }
            // Fast O(1) zero-allocation path for single-key actors (the common case).
            if n == 1 {
                let key = keys[0];
                return self.apply_slot_visibility_state(key, visible);
            }
            let mut matched = false;
            for i in 0..n {
                let Some(key) = self
                    .actor_visibility_keys
                    .get(lower)
                    .and_then(|ks| ks.get(i))
                    .copied()
                else {
                    break;
                };
                matched |= self.apply_slot_visibility_state(key, visible);
            }
            matched
        })
    }

    /// Returns the aggregated current visibility state across all dynamic components registered
    /// under `actor_path` (ASCII case-insensitive): `Some(true)` if any component slot is visible,
    /// `Some(false)` if registered with slots and all are hidden, or `None` if unregistered.
    pub fn is_actor_visible(&self, actor_path: &str) -> Option<bool> {
        with_ascii_lowercase_key(actor_path, |lower| {
            let keys = self.actor_visibility_keys.get(lower)?;
            let mut found_slot = false;
            for key in keys {
                if let Some(slots) = self.dynamic_instances.get(key) {
                    for slot in slots {
                        found_slot = true;
                        if slot.visible {
                            return Some(true);
                        }
                    }
                }
            }
            found_slot.then_some(false)
        })
    }

    /// Returns whether all dynamic components registered under `actor_path` (ASCII
    /// case-insensitive) were initially hidden (`bHidden = true`), or `None` if unregistered.
    pub fn is_actor_initially_hidden(&self, actor_path: &str) -> Option<bool> {
        with_ascii_lowercase_key(actor_path, |lower| {
            let keys = self.actor_visibility_keys.get(lower)?;
            let mut found_slot = false;
            for key in keys {
                if let Some(slots) = self.dynamic_instances.get(key) {
                    for slot in slots {
                        found_slot = true;
                        if !slot.initially_hidden {
                            return Some(false);
                        }
                    }
                }
            }
            found_slot.then_some(true)
        })
    }

    /// Resets every registered dynamic placement back to its `initially_hidden` visibility state.
    pub fn reset_actor_visibility(&mut self) {
        for (&key, slots) in self.dynamic_instances.iter_mut() {
            let mut key_changed = false;
            for slot in slots.iter_mut() {
                let want = !slot.initially_hidden;
                if slot.visible != want {
                    slot.visible = want;
                    slot.visibility_dirty = true;
                    key_changed = true;
                }
            }
            if key_changed && !self.dirty_visibility_keys.contains(&key) {
                self.dirty_visibility_keys.push(key);
            }
        }
    }

    /// Flushes any staged [`Self::set_actor_visibility`] changes to the GPU instance buffer with
    /// zero heap allocations on steady-state frames (single empty check when clean).
    fn flush_dirty_actor_visibility(&mut self, queue: &wgpu::Queue) {
        if self.dirty_visibility_keys.is_empty() {
            return;
        }
        let Some(buffer) = self.instances.as_ref() else {
            self.dirty_visibility_keys.clear();
            return;
        };
        for i in 0..self.dirty_visibility_keys.len() {
            let key = self.dirty_visibility_keys[i];
            let Some(slots) = self.dynamic_instances.get_mut(&key) else {
                continue;
            };
            for slot in slots.iter_mut() {
                if !slot.visibility_dirty {
                    continue;
                }
                if slot.visible {
                    slot.template.world = slot.saved_world;
                    slot.template.normal = slot.saved_normal;
                } else {
                    slot.template.world = zero_scaled_world_at(&slot.saved_world);
                    slot.template.normal = [[0.0; 3]; 3];
                }
                slot.visibility_dirty = false;
                self.visibility_write_scratch.clear();
                instance_bytes(
                    &slot.template,
                    slot.light_ok,
                    slot.shadow_ok,
                    &mut self.visibility_write_scratch,
                );
                debug_assert_eq!(self.visibility_write_scratch.len(), INSTANCE_BYTES as usize);
                queue.write_buffer(buffer, slot.byte_offset, &self.visibility_write_scratch);
                if let Some(batch_idx) = slot.gpu_batch
                    && let Some(batch) = self.batches.get_mut(batch_idx)
                {
                    batch.bounds = None;
                    batch.bounding_sphere = None;
                    if let Some(ib) = batch.instance_bounds.get_mut(slot.instance_index) {
                        *ib = None;
                    }
                    if let Some(is) = batch.instance_spheres.get_mut(slot.instance_index) {
                        *is = None;
                    }
                }
            }
        }
        self.dirty_visibility_keys.clear();
    }

    /// Enables or disables the screen-space depth + luminance Sobel comic ink outline pass (enabled by default;
    /// **UNVERIFIED** host stylized post-process).
    pub fn set_ink_outlines(&mut self, enabled: bool) {
        self.postprocess.config_mut().ink_strength = if enabled {
            DEFAULT_WORLD_INK_STRENGTH
        } else {
            0.0
        };
    }

    /// Whether the world comic ink outline pass is enabled (default `true`).
    pub fn ink_outlines(&self) -> bool {
        self.postprocess.config().ink_strength > 0.0
    }

    /// Sets the maximum number of active dynamic lights uploaded per frame (clamped to
    /// [`MAX_DYNAMIC_LIGHTS`]; **UNVERIFIED** host performance budget).
    pub fn set_max_dynamic_lights(&mut self, max: usize) {
        let clamped = max.min(MAX_DYNAMIC_LIGHTS);
        let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
        if cache.max_dynamic_lights != clamped {
            cache.max_dynamic_lights = clamped;
            cache.dirty = true;
        }
    }

    /// Current per-frame dynamic light cap (`<= MAX_DYNAMIC_LIGHTS`).
    pub fn max_dynamic_lights(&self) -> usize {
        self.light_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .max_dynamic_lights
    }

    /// Configures dynamic light budget, tiny-detail culling thresholds, and post-process render
    /// scale / SSAO for an integrated/software GPU (`true`: [`INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS`]
    /// (`16`) lights, [`INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD`] (`0.008`),
    /// [`INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU`] (`700.0 uu`), `0.75x` internal render scale unless
    /// overridden by `OW_RENDER_SCALE`, and SSAO disabled) or discrete GPU (`false`:
    /// [`DISCRETE_GPU_MAX_DYNAMIC_LIGHTS`] (`64`) lights, [`DEFAULT_DETAIL_CULL_TAN_THRESHOLD`] (`0.004`),
    /// [`DEFAULT_DETAIL_CULL_MIN_DIST_UU`] (`900.0 uu`), `1.0x` render scale unless overridden by
    /// `OW_RENDER_SCALE`, and SSAO enabled; **UNVERIFIED** host performance profiles).
    pub fn set_integrated_gpu_profile(&mut self, integrated: bool) {
        if integrated {
            self.set_max_dynamic_lights(INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS);
            self.set_detail_cull_min_dist_uu(INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU);
            self.set_detail_cull_tan_threshold(INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD);
            self.postprocess.set_integrated_gpu_profile(true);
        } else {
            self.set_max_dynamic_lights(DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
            self.set_detail_cull_min_dist_uu(DEFAULT_DETAIL_CULL_MIN_DIST_UU);
            self.set_detail_cull_tan_threshold(DEFAULT_DETAIL_CULL_TAN_THRESHOLD);
            self.postprocess.set_integrated_gpu_profile(false);
        }
    }

    /// Configures dynamic light budget, tiny-detail culling thresholds, and post-process profile
    /// from a wgpu adapter's [`wgpu::DeviceType`] (**UNVERIFIED** host performance profiles).
    pub fn configure_for_device_type(&mut self, device_type: wgpu::DeviceType) {
        match device_type {
            wgpu::DeviceType::IntegratedGpu
            | wgpu::DeviceType::Cpu
            | wgpu::DeviceType::VirtualGpu => self.set_integrated_gpu_profile(true),
            wgpu::DeviceType::DiscreteGpu => self.set_integrated_gpu_profile(false),
            wgpu::DeviceType::Other => {
                self.set_max_dynamic_lights(DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS);
                self.set_detail_cull_min_dist_uu(DEFAULT_DETAIL_CULL_MIN_DIST_UU);
                self.set_detail_cull_tan_threshold(DEFAULT_DETAIL_CULL_TAN_THRESHOLD);
                self.postprocess.set_integrated_gpu_profile(false);
            }
        }
    }

    /// Sets the minimum distance (uu) before tiny-detail screen-size culling may skip a batch
    /// (**UNVERIFIED** host performance heuristic).
    pub fn set_detail_cull_min_dist_uu(&mut self, min_dist_uu: f32) {
        self.detail_cull_min_dist_uu = if min_dist_uu.is_finite() && min_dist_uu >= 0.0 {
            min_dist_uu
        } else {
            DEFAULT_DETAIL_CULL_MIN_DIST_UU
        };
    }

    /// Current minimum distance (uu) before tiny-detail culling may skip a batch.
    pub fn detail_cull_min_dist_uu(&self) -> f32 {
        self.detail_cull_min_dist_uu
    }

    /// Sets the tiny-detail angular culling threshold (`radius / distance`; `0.0` disables detail
    /// culling; **UNVERIFIED** host performance heuristic).
    pub fn set_detail_cull_tan_threshold(&mut self, tan_threshold: f32) {
        self.detail_cull_tan_threshold = if tan_threshold.is_finite() && tan_threshold >= 0.0 {
            tan_threshold
        } else {
            0.0
        };
    }

    /// Current tiny-detail angular culling threshold (`radius / distance`).
    pub fn detail_cull_tan_threshold(&self) -> f32 {
        self.detail_cull_tan_threshold
    }

    /// Caches `lights` and updates the scene's GPU dynamic light buffer (capped to
    /// [`SceneRenderer::max_dynamic_lights`]). Subsequent [`SceneRenderer::encode_with`] calls
    /// automatically frustum- and distance-cull the cached lights against the active camera and
    /// skip redundant GPU uploads when neither the lights nor the camera changed materially.
    ///
    /// Takes `&self` so callers such as `PlayDrawer` can push merged static + transient combat lights
    /// ([`crate::lighting::merge_frame_dynamic_lights`]) every frame cleanly.
    pub fn update_dynamic_lights(&self, queue: &wgpu::Queue, lights: &[DynamicLight]) -> usize {
        let mut cache = self.light_cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.initialized && cache.cached_lights.as_slice() == lights {
            return self.dynamic_light_count.load(Ordering::Relaxed);
        }
        cache.cached_lights.clear();
        cache.cached_lights.extend_from_slice(lights);
        cache.dirty = true;
        cache.initialized = true;
        let cap = cache.max_dynamic_lights.min(MAX_DYNAMIC_LIGHTS);
        if !cache.has_encoded_frame {
            // Upload an immediate capped baseline before the first rendered frame so the GPU buffer
            // and `dynamic_light_count()` are ready right after startup/tests; `dirty` stays true so
            // the first `encode_with` frustum-culls against the real camera.
            let selected = select_dynamic_lights(&cache.cached_lights, cap);
            let count = pack_dynamic_lights_ordered_into(&selected, cap, &mut cache.pack_scratch);
            queue.write_buffer(&self.lights_buffer, 0, &cache.pack_scratch);
            self.dynamic_light_count.store(count, Ordering::Relaxed);
            count
        } else {
            // In steady-state frame rendering (`PlayDrawer`), defer the single GPU upload to
            // `encode_with_backdrop` right after this call so we frustum-cull and write once.
            let valid_capped = cache
                .cached_lights
                .iter()
                .filter(|l| l.is_valid())
                .take(cap)
                .count();
            self.dynamic_light_count.store(valid_capped, Ordering::Relaxed);
            valid_capped
        }
    }

    /// Caches `lights` and immediately frustum-culls, ranks by camera importance (keeping
    /// `Transient.*` combat lights in priority slots), caps to [`SceneRenderer::max_dynamic_lights`],
    /// and uploads the visible subset into the GPU light buffer with zero buffer reallocation.
    pub fn update_dynamic_lights_for_camera(
        &mut self,
        queue: &wgpu::Queue,
        lights: &[DynamicLight],
        frustum: &Frustum,
        eye: [f32; 3],
    ) -> usize {
        {
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.cached_lights.clear();
            cache.cached_lights.extend_from_slice(lights);
            cache.dirty = true;
            cache.initialized = true;
            cache.last_cull_camera = None;
        }
        self.cull_and_upload_cached_lights(queue, frustum, eye, None)
    }

    /// Uploads up to [`SceneRenderer::max_dynamic_lights`] finite point/spot lights into the scene's
    /// GPU light buffer and caches the full slice for automatic per-frame frustum culling.
    pub fn set_dynamic_lights(&mut self, queue: &wgpu::Queue, lights: &[DynamicLight]) {
        let _ = self.update_dynamic_lights(queue, lights);
        self.sync_terrain_dynamic_lights_and_twilight(queue);
    }

    /// Number of active dynamic point/spot lights currently uploaded to the GPU.
    pub fn dynamic_light_count(&self) -> usize {
        self.dynamic_light_count.load(Ordering::Relaxed)
    }

    /// Frustum-culls `light_cache.cached_lights` against `frustum` + `dynamic_light_cull_distance_uu`
    /// and uploads the ranked top `max_dynamic_lights` subset into `lights_buffer` using reused
    /// scratch buffers (zero per-frame heap allocations).
    fn cull_and_upload_cached_lights(
        &mut self,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        eye: [f32; 3],
        cam_snapshot: Option<LightCullCamera>,
    ) -> usize {
        let max_dist = f64::from(self.dynamic_light_cull_distance_uu);
        let cam_finite = eye.iter().all(|c| c.is_finite());
        let use_dist_cull = cam_finite && max_dist.is_finite() && max_dist >= 0.0;
        let eye64 = if cam_finite {
            [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])]
        } else {
            [0.0; 3]
        };

        let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
        let DynamicLightCache {
            cached_lights,
            visible_indices,
            pack_scratch,
            max_dynamic_lights,
            dirty,
            last_cull_camera,
            ..
        } = cache;

        visible_indices.clear();
        let cap = (*max_dynamic_lights).min(MAX_DYNAMIC_LIGHTS);
        if cap > 0 {
            for (idx, light) in cached_lights.iter().enumerate() {
                if !light.is_valid() {
                    continue;
                }
                if !frustum.intersects_sphere(light.position, light.radius) {
                    continue;
                }
                if use_dist_cull {
                    let dx = f64::from(light.position[0]) - eye64[0];
                    let dy = f64::from(light.position[1]) - eye64[1];
                    let dz = f64::from(light.position[2]) - eye64[2];
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    let limit = max_dist + f64::from(light.radius);
                    let limit_sq = limit * limit;
                    if dist_sq.is_finite() && limit_sq.is_finite() && dist_sq > limit_sq {
                        continue;
                    }
                }
                visible_indices.push(idx);
            }
            if visible_indices.len() > cap {
                let cmp = |&ia: &usize, &ib: &usize| {
                    let a = &cached_lights[ia];
                    let b = &cached_lights[ib];
                    let a_trans = a.path.starts_with("Transient.");
                    let b_trans = b.path.starts_with("Transient.");
                    b_trans
                        .cmp(&a_trans)
                        .then_with(|| {
                            camera_light_importance(b, eye)
                                .total_cmp(&camera_light_importance(a, eye))
                        })
                        .then_with(|| b.score().total_cmp(&a.score()))
                        .then_with(|| a.level.cmp(&b.level))
                        .then_with(|| a.path.cmp(&b.path))
                        .then_with(|| ia.cmp(&ib))
                };
                visible_indices.select_nth_unstable_by(cap, cmp);
                visible_indices.truncate(cap);
                visible_indices.sort_unstable_by(cmp);
            }
        }
        let active = pack_dynamic_lights_ordered_into(
            visible_indices.iter().map(|&i| &cached_lights[i]),
            cap,
            pack_scratch,
        );
        queue.write_buffer(&self.lights_buffer, 0, pack_scratch);
        self.dynamic_light_count.store(active, Ordering::Relaxed);
        if let Some(terrain) = &mut self.terrain {
            terrain.write_dynamic_lights_packed(queue, pack_scratch, active);
        }
        *last_cull_camera = cam_snapshot;
        *dirty = false;
        active
    }

    /// Synchronizes the GPU dynamic light buffer for the current frame, skipping frustum culling
    /// and GPU upload whenever lights are unchanged and the camera moved `<= 32 uu` and rotated
    /// `<= 3 deg` (**UNVERIFIED** host caching heuristic).
    fn sync_dynamic_lights_for_frame(
        &mut self,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        view_proj: &Mat4,
        eye: [f32; 3],
    ) {
        let cam_snapshot = extract_camera_orientation(view_proj, eye);
        let should_update = {
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.has_encoded_frame = true;
            if cache.cached_lights.is_empty() {
                if cache.dirty {
                    let active = pack_dynamic_lights_ordered_into(
                        std::iter::empty(),
                        0,
                        &mut cache.pack_scratch,
                    );
                    queue.write_buffer(&self.lights_buffer, 0, &cache.pack_scratch);
                    self.dynamic_light_count.store(active, Ordering::Relaxed);
                    if let Some(terrain) = &mut self.terrain {
                        terrain.write_dynamic_lights_packed(queue, &cache.pack_scratch, active);
                    }
                    cache.dirty = false;
                    cache.last_cull_camera = cam_snapshot;
                }
                return;
            }
            if cache.dirty {
                true
            } else {
                match (cache.last_cull_camera, cam_snapshot) {
                    (Some(prev), Some(curr)) => camera_moved_or_rotated(prev, curr),
                    _ => true,
                }
            }
        };
        if should_update {
            let _ = self.cull_and_upload_cached_lights(queue, frustum, eye, cam_snapshot);
        }
    }

    /// Attaches or detaches a [`TerrainRenderer`] drawn in the main opaque scene render pass.
    pub fn set_terrain(&mut self, terrain: Option<TerrainRenderer>) {
        self.terrain = terrain;
        self.terrain_shadow_bound = false;
        self.terrain_sm3_bound = self
            .terrain
            .as_ref()
            .is_some_and(|t| t.sm3_runtime_stats().is_some());
        if let Some(t) = self.terrain.as_mut() {
            t.set_sm3_shaders_enabled(self.sm3_shaders_enabled);
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            if cache.initialized {
                cache.dirty = true;
            }
        }
    }

    /// Currently attached [`TerrainRenderer`], if any.
    pub fn terrain(&self) -> Option<&TerrainRenderer> {
        self.terrain.as_ref()
    }

    /// Mutable reference to the currently attached [`TerrainRenderer`], if any, allowing callers
    /// such as `play/drawer.rs` to forward per-frame dynamic lights and twilight state directly.
    pub fn terrain_mut(&mut self) -> Option<&mut TerrainRenderer> {
        self.terrain.as_mut()
    }

    /// Synchronizes the attached [`TerrainRenderer`]'s twilight near-fog guard weight and packed
    /// dynamic point/spot lights from this `SceneRenderer`'s current lighting and light cache
    /// (**UNVERIFIED** host integration helper).
    pub fn sync_terrain_dynamic_lights_and_twilight(&mut self, queue: &wgpu::Queue) {
        let Some(terrain) = &mut self.terrain else {
            return;
        };
        let twilight = if self.lighting.fog.sky_twilight_weight.is_finite() {
            self.lighting.fog.sky_twilight_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        terrain.set_twilight_weight(twilight);
        let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
        let active = self.dynamic_light_count.load(Ordering::Relaxed);
        terrain.write_dynamic_lights_packed(queue, &cache.pack_scratch, active);
    }

    /// Attaches or detaches a [`BspRenderer`] drawn in the main opaque scene render pass.
    pub fn set_bsp(&mut self, bsp: Option<BspRenderer>) {
        self.bsp = bsp;
    }

    /// Currently attached [`BspRenderer`], if any.
    pub fn bsp(&self) -> Option<&BspRenderer> {
        self.bsp.as_ref()
    }

    /// The number of instanced draws a frame issues for opaque, masked and sky batches; blended batches are drawn
    /// one instance at a time ([`SceneRenderer::blended_instances`]).
    pub fn draw_calls(&self) -> usize {
        self.batches.iter().filter(|b| !b.pass.blended()).count()
    }

    /// Blended instances, each its own draw in back-to-front order.
    pub fn blended_instances(&self) -> usize {
        self.batches
            .iter()
            .filter(|b| b.pass.blended())
            .map(|b| b.instances as usize)
            .sum()
    }

    /// Number of opaque instanced batches submitted to the depth pre-pass in the most recent frame.
    pub fn last_depth_prepass_draws(&self) -> usize {
        self.last_depth_prepass_draws
    }

    /// Number of opaque, masked, and sky instanced batches actually submitted in the most recent frame
    /// after frustum culling.
    pub fn last_visible_draws(&self) -> usize {
        self.last_visible_draws
    }

    /// Number of opaque and masked instanced batches culled by the camera frustum in the most recent frame.
    pub fn last_culled_draws(&self) -> usize {
        self.last_culled_draws
    }

    /// Number of blended instances actually submitted in the most recent frame after frustum culling.
    pub fn last_visible_blended(&self) -> usize {
        self.last_visible_blended
    }

    /// Number of blended instances culled by the camera frustum in the most recent frame.
    pub fn last_culled_blended(&self) -> usize {
        self.last_culled_blended
    }

    /// GPU render-pass state bind counts from the most recent frame.
    pub fn last_state_binds(&self) -> StateBindStats {
        self.last_state_binds
    }

    /// Number of times resize-invariant per-frame fullscreen pass bind groups (`light_attenuation`,
    /// `edge_apply`, `height_fog`, `scene_copy`) were created (increments only on initial target
    /// creation or viewport resize; `0` hot-path rebuilds on steady-state frames).
    pub fn encode_bind_group_rebuilds(&self) -> usize {
        self.encode_bind_group_rebuilds
    }

    /// Encodes one frame into `target` (`width` x `height`, the renderer's format) seen through `view_proj` from
    /// `eye` (uu): the sky, the opaque and masked batches, attached terrain and BSP geometry, then every blended
    /// instance back to front.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
    ) {
        self.encode_with(device, queue, encoder, target, size, view_proj, eye, &mut |_| {});
    }

    /// [`SceneRenderer::encode`] with `world` called inside the scene pass, after the opaque/masked static meshes,
    /// terrain, and BSP batches and before the blended ones (lane H-PAWNS: skinned pawns drawn as world objects,
    /// depth-tested against the scene and under its translucency). `world` may set any pipeline, bind group and
    /// buffer whose layout fits the pass (this format, [`DEPTH_FORMAT`], one sample); the scene's own bindings are
    /// set again after it.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
    ) {
        let backdrop = self.postprocess.inventory_backdrop();
        self.encode_with_backdrop(device, queue, encoder, target, size, view_proj, eye, backdrop, world);
    }

    /// [`SceneRenderer::encode_with`] with an explicit per-frame [`crate::postprocess::InventoryBackdropParams`]
    /// forwarded into [`PostProcessPass::encode_resolve_with_backdrop`] (zero cost when
    /// `InventoryBackdropParams::disabled()`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_backdrop(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
    ) {
        self.encode_with_backdrop_and_viewmodel(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            eye,
            backdrop,
            world,
            |_, _| {},
        );
    }

    /// Registers an optional first-person viewmodel reverse-Z `Depth32Float` view (with
    /// `TEXTURE_BINDING` usage) to isolate foreground arms/weapon pixels during the next
    /// post-process resolve pass (`FForegroundEdgeDetection`, zero world-ink bleed, zero world
    /// SSAO/sky bleed). Consumed once per frame; callers that create or resize the viewmodel depth
    /// buffer inside the viewmodel callback should prefer
    /// [`SceneRenderer::encode_with_backdrop_and_viewmodel_depth`].
    pub fn set_viewmodel_depth_view(&mut self, view: Option<wgpu::TextureView>) {
        self.pending_vm_depth = view;
    }

    /// [`SceneRenderer::encode_with_backdrop`] with an additional `viewmodel_pass` callback invoked on
    /// the HDR scene colour attachment (`SCENE_HDR_FORMAT`) after world + blended passes finish and
    /// BEFORE [`PostProcessPass::encode_resolve_with_backdrop`], so first-person weapons participate
    /// in HDR bloom, ACES filmic tone mapping, and BL2 colour grading while using their own depth pass
    /// (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_backdrop_and_viewmodel<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
        viewmodel_pass: F,
    ) where
        F: FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    {
        self.encode_with_backdrop_and_viewmodel_depth(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            eye,
            backdrop,
            world,
            |enc, hdr| {
                viewmodel_pass(enc, hdr);
                None
            },
        );
    }

    /// [`SceneRenderer::encode_with_backdrop_and_viewmodel`] where `viewmodel_pass` returns an
    /// optional `Depth32Float` view (with `TEXTURE_BINDING` usage) populated by the first-person
    /// arms + weapon pass, forwarding it into
    /// [`PostProcessPass::encode_resolve_with_backdrop_and_vm_depth`] so foreground pixels skip
    /// world SSAO, world `is_sky` exposure, and world-depth Willow ink and instead run BL2's
    /// two-sided `FForegroundEdgeDetection` (**UNVERIFIED** live calibration).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_backdrop_and_viewmodel_depth<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
        viewmodel_pass: F,
    ) where
        F: FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Option<wgpu::TextureView>,
    {
        self.flush_dirty_actor_visibility(queue);
        let sky_tod = self.sky_time_of_day();
        let (mut eff_lighting, raw_shadow_strength, shadow_bias, sky_tint_rgb) =
            self.effective_frame_lighting();
        // Exact BL2 HDR BasePass scale: when rendering a real cooked scene (`raw_sky.is_some()`)
        // through the HDR pipeline (`hdr_post_process()`), feed unscaled linear HDR radiance
        // (`exposure = 1.0`, NOT legacy SDR `1 / peak`) and exact raw cooked `SkyLight` (NOT
        // `calibrate_outdoor_gi_hemisphere` SDR inflation) into `UberPostProcess`
        // (`Tonemapper_Customizable`, `Range = 14.0`, `Scale = 1.0..1.5`; `basepass_fog_sky_spec.md` §1.4,
        // `ink_lut_hud_spec.md` §2.4).
        if self.hdr_post_process()
            && let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
        {
            eff_lighting.exposure = 1.0;
            eff_lighting.sky_upper = raw_u;
            eff_lighting.sky_lower = raw_l;
        }
        let pass_mode = self.debug_pass_mode;
        let run_dshadow = pass_mode != DebugPassMode::NoDShadowNoFogNoPost;
        let run_world_edge = self.ink_outlines() && pass_mode == DebugPassMode::Final;
        let run_fog = matches!(
            pass_mode,
            DebugPassMode::Final | DebugPassMode::NoOutline | DebugPassMode::NoPost
        );
        let run_uber_post = self.hdr_post_process()
            && matches!(pass_mode, DebugPassMode::Final | DebugPassMode::NoOutline);
        let shadow_strength = if run_dshadow { raw_shadow_strength } else { 0.0 };
        let cam_orient = extract_camera_orientation(view_proj, eye);
        let cam_fwd = cam_orient.map_or([1.0, 0.0, 0.0], |c| c.forward);
        let cam_fwd_f32 = [cam_fwd[0] as f32, cam_fwd[1] as f32, cam_fwd[2] as f32];
        let sun_peak = eff_lighting
            .sun[0]
            .max(eff_lighting.sun[1])
            .max(eff_lighting.sun[2]);
        let shadow_vp_opt = if shadow_strength > 0.0
            && sun_peak.is_finite()
            && sun_peak > 1e-4
            && self.instances.is_some()
            && size.0 > 0
            && size.1 > 0
        {
            compute_directional_shadow_vp(
                eff_lighting.sun_direction,
                eye,
                cam_fwd,
                self.shadow_map_dim,
            )
        } else {
            None
        };
        let shadow_active = shadow_vp_opt.is_some();
        let shadow_vp = shadow_vp_opt.unwrap_or(Mat4::IDENTITY);
        let shadow_params = [
            shadow_strength,
            shadow_bias,
            1.0 / (self.shadow_map_dim as f32),
            if shadow_active { 1.0 } else { 0.0 },
        ];
        if shadow_active {
            let mut shadow_mat_bytes = [0u8; 64];
            let mut pos = 0usize;
            for col in &shadow_vp.cols {
                for &v in col {
                    shadow_mat_bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
                    pos += 4;
                }
            }
            queue.write_buffer(&self.shadow_globals, 0, &shadow_mat_bytes);
        }
        let has_active_fog = run_fog
            && (eff_lighting.fog.max_opacity > 0.0
                || eff_lighting
                    .fog
                    .secondary
                    .is_some_and(|l2| l2.max_opacity > 0.0));
        let inv_vp_opt = invert_mat4_f64(view_proj);
        let use_fullscreen_fog = has_active_fog && inv_vp_opt.is_some();
        let opaque_inline_fog = has_active_fog && !use_fullscreen_fog;
        let has_borealis_effective =
            self.has_borealis_mesh && self.live_overrides.aurora_intensity.is_none();
        queue.write_buffer(
            &self.globals,
            0,
            &globals_bytes_full(
                view_proj,
                eye,
                cam_fwd_f32,
                &eff_lighting,
                sky_tod,
                &shadow_vp,
                shadow_params,
                sky_tint_rgb,
                opaque_inline_fog,
                run_fog,
                has_borealis_effective,
            ),
        );
        // Auto-bind real BL2 `FTerrainVertexFactory` SM3 shaders onto an attached `TerrainRenderer`
        // once on first active SM3 frame when not explicitly bound via `bind_terrain_sm3`.
        if self.sm3_shaders_enabled
            && !self.terrain_sm3_bound
            && self.terrain.as_ref().is_some_and(|t| t.mesh_count() > 0)
            && self.sm3_library.is_some()
        {
            let _ = self.bind_terrain_sm3(device, queue, None, |_, _| None);
        }
        let sm3_frame_opt = if self.sm3_shaders_enabled
            && (self.sm3_runtime.is_some()
                || self
                    .terrain
                    .as_ref()
                    .is_some_and(TerrainRenderer::sm3_shaders_enabled))
        {
            let (raw_u, raw_l) = eff_lighting
                .fog
                .raw_sky
                .unwrap_or((eff_lighting.sky_upper, eff_lighting.sky_lower));
            let lm_tint = eff_lighting
                .fog
                .lightmap_tint
                .unwrap_or([1.0, 1.0, 1.0]);
            let tod_spec = eff_lighting.fog.tod_specular_tint.unwrap_or(lm_tint);
            let sdf = eff_lighting.fog.sdf_shadow_params;
            let sm3_frame = Sm3FrameUniforms {
                view_proj: *view_proj,
                inv_view_proj: inv_vp_opt.unwrap_or(Mat4::IDENTITY),
                viewport_size: [size.0, size.1],
                near_plane: crate::camera::NEAR,
                camera_pos: eye,
                sun_dir: eff_lighting.sun_direction,
                sun_color: eff_lighting.sun,
                sky_upper: eff_lighting.sky_upper,
                sky_lower: eff_lighting.sky_lower,
                raw_sky_upper: raw_u,
                raw_sky_lower: raw_l,
                lightmap_tint: lm_tint,
                tod_specular_tint: tod_spec,
                sdf_shadow_params: sdf,
                rim_color: eff_lighting.rim_color().unwrap_or([0.0, 0.0, 0.0]),
                exposure: eff_lighting.exposure,
                time_sec: if eff_lighting.fog.sky_time_sec.is_finite() {
                    eff_lighting.fog.sky_time_sec
                } else {
                    0.0
                },
                receive_dynamic_shadows: shadow_active && inv_vp_opt.is_some(),
                sky_time_of_day_override: sky_tod,
                sky_brightness_override: eff_lighting.fog.sky_brightness_override,
                cloud_brightness_override: eff_lighting.fog.sky_cloud_brightness_override,
                cloud_cap_opacity_override: eff_lighting.fog.sky_cloud_cap_opacity_override,
                sun_spot_brightness_override: (eff_lighting.fog.sky_sun_spot_brightness.is_finite()
                    && eff_lighting.fog.sky_sun_spot_brightness > 0.0)
                    .then_some(eff_lighting.fog.sky_sun_spot_brightness),
                enable_aurora_override: eff_lighting.fog.enable_aurora_override,
                sky_horizon_color_multiplier_override: eff_lighting
                    .fog
                    .sky_horizon_color_multiplier_override,
            };
            if let Some(sm3) = &mut self.sm3_runtime {
                sm3.update_uniforms(queue, &sm3_frame);
            }
            self.last_sm3_frame_uniforms = Some(sm3_frame);
            Some(sm3_frame)
        } else {
            None
        };
        // Terrain and BSP render unfogged into HDR SceneColor so pre-fog EdgeApply inks them
        // cleanly and fullscreen HeightFog Pass 4 applies identical exact BL2 fog across all passes.
        let mut unfogged_lighting = eff_lighting.with_fog(FogParams::disabled());
        if let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
            && self.hdr_post_process()
        {
            unfogged_lighting.sky_upper = raw_u;
            unfogged_lighting.sky_lower = raw_l;
        }
        if let Some(terrain) = &mut self.terrain
            && terrain.mesh_count() > 0
        {
            if !self.terrain_shadow_bound {
                terrain.set_directional_shadow_map(
                    device,
                    &self.shadow_depth_view,
                    &self.shared_resources.shadow_sampler,
                );
                self.terrain_shadow_bound = true;
            }
            terrain.update_directional_shadow(queue, &shadow_vp, shadow_params);
            let twilight = if eff_lighting.fog.sky_twilight_weight.is_finite() {
                eff_lighting.fog.sky_twilight_weight.clamp(0.0, 1.0)
            } else {
                0.0
            };
            terrain.set_twilight_weight(twilight);
            let cam = TerrainCameraUniform {
                view_proj: *view_proj,
                camera_pos: eye,
            };
            let light = unfogged_lighting.to_terrain_uniform();
            let _ = terrain.update_uniforms_with_twilight(queue, &cam, &light, twilight);
            if let Some(ref sm3_frame) = sm3_frame_opt {
                terrain.update_sm3_uniforms(queue, sm3_frame);
            }
        }
        if let Some(bsp) = &self.bsp
            && bsp.batch_count() > 0
        {
            let cam = BspCameraUniform::new(*view_proj, eye);
            let light = unfogged_lighting.to_bsp_uniform();
            let _ = bsp.write_uniforms(&cam, &light);
        }
        if size.0 == 0 || size.1 == 0 {
            self.pending_vm_depth = None;
            self.last_depth_prepass_draws = 0;
            self.last_visible_draws = 0;
            self.last_culled_draws = 0;
            self.last_visible_blended = 0;
            self.last_culled_blended = 0;
            self.last_state_binds = StateBindStats::default();
            return;
        }
        let frustum = Frustum::from_view_proj(view_proj);
        self.sync_dynamic_lights_for_frame(queue, &frustum, view_proj, eye);
        // Scale down detail culling threshold when strongly zoomed in (ADS sniper scopes, focal > 2.0)
        // so scoped-in distant detail meshes stay crisp (**UNVERIFIED** host heuristic).
        let effective_detail_tan = match cam_orient {
            Some(cam) if cam.focal > 2.0 => (f64::from(self.detail_cull_tan_threshold) * (2.0 / cam.focal)) as f32,
            _ => self.detail_cull_tan_threshold,
        };
        let detail_min_dist = self.detail_cull_min_dist_uu;
        let (scene_color_view, depth) = self.postprocess.begin_scene(device, size.0, size.1);
        let targets_gen = self.postprocess.targets_generation();
        if self
            .cached_encode_bgs
            .as_ref()
            .is_none_or(|c| c.targets_gen != targets_gen)
        {
            let light_attenuation_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen-space light attenuation (cached)"),
                layout: &self.shared_resources.light_attenuation_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.shadow_depth_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(
                            &self.shared_resources.shadow_sampler,
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.light_attenuation_uniform.as_entire_binding(),
                    },
                ],
            });
            let edge_apply_world_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("world edge apply (cached)"),
                layout: &self.shared_resources.edge_apply_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.edge_apply_world_uniform.as_entire_binding(),
                    },
                ],
            });
            let height_fog_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fullscreen height fog (cached)"),
                layout: &self.shared_resources.height_fog_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.height_fog_uniform.as_entire_binding(),
                    },
                ],
            });
            let scene_copy_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene color/depth copy (cached)"),
                layout: &self.shared_resources.scene_copy_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&scene_color_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.scene_copy_uniform.as_entire_binding(),
                    },
                ],
            });
            self.cached_encode_bgs = Some(CachedEncodeBindGroups {
                targets_gen,
                light_attenuation_bg,
                edge_apply_world_bg,
                height_fog_bg,
                scene_copy_bg,
            });
            self.encode_bind_group_rebuilds = self.encode_bind_group_rebuilds.saturating_add(1);
        }
        let mut visible_draws = 0usize;
        let mut culled_draws = 0usize;
        let mut visible_blended = 0usize;
        let mut culled_blended = 0usize;
        let mut state_binds = StateBindStats::default();

        // Pass 0: Real-time 2048x2048 directional sun shadow map pass (opaque + masked casters
        // inside the texel-snapped orthographic shadow frustum; skips sky & blended geometry).
        if shadow_active
            && let Some(instances) = &self.instances
        {
            let shadow_frustum = Frustum::from_view_proj(&shadow_vp);
            self.shadow_opaque_scratch.clear();
            self.shadow_masked_scratch.clear();
            for (i, b) in self.batches.iter().enumerate() {
                if b.pass != Pass::Opaque && b.pass != Pass::Masked {
                    continue;
                }
                if let Some((min, max)) = b.bounds
                    && !shadow_frustum.intersects_aabb(min, max)
                {
                    continue;
                }
                if b.pass == Pass::Opaque {
                    self.shadow_opaque_scratch.push(i);
                } else {
                    self.shadow_masked_scratch.push(i);
                }
            }
            let mut spass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("directional_shadow_pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            spass.set_bind_group(0, &self.shadow_globals_group, &[]);
            spass.set_vertex_buffer(1, instances.slice(..));
            if !self.shadow_opaque_scratch.is_empty() {
                spass.set_pipeline(&self.shared_resources.shadow_opaque_pipeline);
                let mut bound_mesh: Option<u32> = None;
                for &batch_idx in &self.shadow_opaque_scratch {
                    let b = &self.batches[batch_idx];
                    let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                        continue;
                    };
                    if bound_mesh != Some(b.key.mesh) {
                        let vslice = self.vertex_arenas[mesh.vertices.arena]
                            .slice(mesh.vertices.range.clone());
                        let islice = self.index_arenas[mesh.indices.arena]
                            .slice(mesh.indices.range.clone());
                        spass.set_vertex_buffer(0, vslice);
                        spass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                        bound_mesh = Some(b.key.mesh);
                    }
                    let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) else {
                        continue;
                    };
                    let first = b.first_index;
                    spass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                }
            }
            if !self.shadow_masked_scratch.is_empty() {
                spass.set_pipeline(&self.shared_resources.shadow_masked_pipeline);
                let mut bound_mat: Option<Option<u32>> = None;
                let mut bound_mesh: Option<u32> = None;
                for &batch_idx in &self.shadow_masked_scratch {
                    let b = &self.batches[batch_idx];
                    let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                        continue;
                    };
                    let resolved_mat = b
                        .key
                        .material
                        .filter(|&m| (m as usize) < self.material_groups.len());
                    if bound_mat != Some(resolved_mat) {
                        let group = resolved_mat
                            .and_then(|m| self.material_groups.get(m as usize))
                            .unwrap_or(&self.default_group);
                        spass.set_bind_group(1, group, &[]);
                        bound_mat = Some(resolved_mat);
                    }
                    if bound_mesh != Some(b.key.mesh) {
                        let vslice = self.vertex_arenas[mesh.vertices.arena]
                            .slice(mesh.vertices.range.clone());
                        let islice = self.index_arenas[mesh.indices.arena]
                            .slice(mesh.indices.range.clone());
                        spass.set_vertex_buffer(0, vslice);
                        spass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                        bound_mesh = Some(b.key.mesh);
                    }
                    let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) else {
                        continue;
                    };
                    let first = b.first_index;
                    spass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                }
            }
        }

        // Run frustum and tiny-detail culling ONCE per frame into reusable scratch lists so the
        // opaque depth pre-pass and main color pass draw the exact same visible batches without
        // repeating visibility checks or allocating on the heap.
        self.sky_visible_scratch.clear();
        self.opaque_visible_scratch.clear();
        self.masked_visible_scratch.clear();
        self.blended_scratch.clear();
        if self.instances.is_some() {
            for (i, b) in self.batches.iter().enumerate() {
                if !self.decals_enabled && b.is_decal {
                    continue;
                }
                if b.pass.blended() {
                    if let Some((min, max)) = b.bounds
                        && !frustum.intersects_aabb(min, max)
                    {
                        culled_blended += b.origins.len();
                        continue;
                    }
                    if let Some((center, radius)) = b.bounding_sphere
                        && should_cull_tiny_detail_sphere(
                            center,
                            radius,
                            eye,
                            detail_min_dist,
                            effective_detail_tan,
                        )
                    {
                        culled_blended += b.origins.len();
                        continue;
                    }
                    for (k, origin) in b.origins.iter().enumerate() {
                        if let Some((min, max)) = b.instance_bounds.get(k).copied().flatten()
                            && !frustum.intersects_aabb(min, max)
                        {
                            culled_blended += 1;
                            continue;
                        }
                        if let Some((center, radius)) = b.instance_spheres.get(k).copied().flatten()
                            && should_cull_tiny_detail_sphere(
                                center,
                                radius,
                                eye,
                                detail_min_dist,
                                effective_detail_tan,
                            )
                        {
                            culled_blended += 1;
                            continue;
                        }
                        self.blended_scratch
                            .push((i, u32::try_from(k).unwrap_or(u32::MAX), *origin));
                    }
                } else if b.pass == Pass::Sky {
                    self.sky_visible_scratch.push(i);
                    visible_draws += 1;
                } else {
                    if let Some((min, max)) = b.bounds
                        && !frustum.intersects_aabb(min, max)
                    {
                        culled_draws += 1;
                        continue;
                    }
                    if let Some((center, radius)) = b.bounding_sphere
                        && should_cull_tiny_detail_sphere(
                            center,
                            radius,
                            eye,
                            detail_min_dist,
                            effective_detail_tan,
                        )
                    {
                        culled_draws += 1;
                        continue;
                    }
                    if b.pass == Pass::Opaque {
                        self.opaque_visible_scratch.push(i);
                    } else {
                        self.masked_visible_scratch.push(i);
                    }
                    visible_draws += 1;
                }
            }
        }

        // Pass 1: Vertex-only reverse-Z depth pre-pass for all visible opaque batches and terrain
        // (zero fragment shading, zero material/lighting binds) so Pass 1.5 `LightAttenuation`
        // resolves CSM shadows on both static meshes and terrain, and Pass 2 rejects occluded pixels.
        let mut depth_prepass_draws = 0usize;
        let has_opaque_prepass =
            self.instances.is_some() && !self.opaque_visible_scratch.is_empty();
        let has_terrain_prepass = self.terrain.as_ref().is_some_and(|t| t.mesh_count() > 0);
        let ran_depth_prepass = if has_opaque_prepass || has_terrain_prepass {
            let mut prepass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth_prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if let Some(instances) = &self.instances
                && !self.opaque_visible_scratch.is_empty()
            {
                prepass.set_bind_group(0, &self.globals_group, &[]);
                prepass.set_vertex_buffer(1, instances.slice(..));
                let mut bound_pipeline: Option<(bool, bool)> = None;
                let mut bound_mesh: Option<u32> = None;
                for &batch_idx in &self.opaque_visible_scratch {
                    let b = &self.batches[batch_idx];
                    let (Some(mesh), Some(pipeline)) = (
                        self.meshes.get(b.key.mesh as usize),
                        self.depth_prepass_pipelines
                            .get(&(b.key.two_sided, b.key.mirrored)),
                    ) else {
                        continue;
                    };
                    let pkey = (b.key.two_sided, b.key.mirrored);
                    if bound_pipeline != Some(pkey) {
                        prepass.set_pipeline(pipeline);
                        bound_pipeline = Some(pkey);
                    }
                    if bound_mesh != Some(b.key.mesh) {
                        let vslice = self.vertex_arenas[mesh.vertices.arena]
                            .slice(mesh.vertices.range.clone());
                        let islice = self.index_arenas[mesh.indices.arena]
                            .slice(mesh.indices.range.clone());
                        prepass.set_vertex_buffer(0, vslice);
                        prepass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                        bound_mesh = Some(b.key.mesh);
                    }
                    let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) else {
                        continue;
                    };
                    let first = b.first_index;
                    prepass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                    depth_prepass_draws += 1;
                }
            }
            if let Some(terrain) = &self.terrain
                && terrain.mesh_count() > 0
            {
                terrain.draw_depth_prepass(&mut prepass);
            }
            true
        } else {
            false
        };

        // Pass 1.5: Screen-space directional CSM `LightAttenuationTexture` resolve pass for
        // live SM3 material shaders (`TBasePassPixelShaderFDirectionalLightLightMapPolicy` &
        // `TLightPixelShaderFDirectionalLightPolicy`; **UNVERIFIED** against live `Borderlands2.exe`).
        // Reconstructs world position from the depth pre-pass and resolves 3x3 PCF directional
        // shadows into a viewport-sized `Rgba8Unorm` target bound as `LightAttenuationTexture`.
        let scene_size = self.postprocess.scene_size().unwrap_or(size);
        let any_sm3_needs_la = self.sm3_runtime.is_some()
            || self
                .terrain
                .as_ref()
                .is_some_and(TerrainRenderer::sm3_shaders_enabled);
        if self.sm3_shaders_enabled
            && any_sm3_needs_la
            && scene_size.0 > 0
            && scene_size.1 > 0
        {
            let needs_alloc = self
                .light_attenuation_target
                .as_ref()
                .is_none_or(|t| t.size != scene_size);
            if needs_alloc {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("sm3 light attenuation"),
                    size: wgpu::Extent3d {
                        width: scene_size.0,
                        height: scene_size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                let err = crate::executor::block_on(scope.pop());
                if let Some(e) = err {
                    eprintln!("render: light_attenuation texture validation error: {e}");
                    if let Some(sm3) = self.sm3_runtime.as_mut() {
                        let views = Sm3ViewportViews {
                            light_attenuation: &self.shared_resources.white_linear,
                            scene_color: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.grey, |t| &t.color_view),
                            scene_depth: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
                        };
                        let _ = sm3.rebind_viewport_targets(
                            device,
                            &views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        );
                    }
                    if let Some(terrain) = self.terrain.as_mut() {
                        let _ = terrain.rebind_sm3_light_attenuation(
                            device,
                            &self.shared_resources.white_linear,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        );
                    }
                    self.light_attenuation_target = None;
                } else {
                    let rebound_static = self.sm3_runtime.as_mut().is_none_or(|sm3| {
                        let views = Sm3ViewportViews {
                            light_attenuation: &view,
                            scene_color: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.grey, |t| &t.color_view),
                            scene_depth: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
                        };
                        sm3.rebind_viewport_targets(
                            device,
                            &views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        )
                    });
                    let rebound_terrain = self.terrain.as_mut().is_none_or(|terrain| {
                        terrain.rebind_sm3_light_attenuation(
                            device,
                            &view,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        )
                    });
                    if rebound_static && rebound_terrain {
                        self.light_attenuation_target = Some(LightAttenuationTarget {
                            size: scene_size,
                            _texture: tex,
                            view,
                        });
                    } else {
                        if let Some(sm3) = self.sm3_runtime.as_mut() {
                            let views = Sm3ViewportViews {
                                light_attenuation: &self.shared_resources.white_linear,
                                scene_color: self
                                    .scene_copy_targets
                                    .as_ref()
                                    .map_or(&self.shared_resources.grey, |t| &t.color_view),
                                scene_depth: self
                                    .scene_copy_targets
                                    .as_ref()
                                    .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
                            };
                            let _ = sm3.rebind_viewport_targets(
                                device,
                                &views,
                                &self.shared_resources.sampler,
                                &self.shared_resources.clamp_sampler,
                            );
                        }
                        if let Some(terrain) = self.terrain.as_mut() {
                            let _ = terrain.rebind_sm3_light_attenuation(
                                device,
                                &self.shared_resources.white_linear,
                                &self.shared_resources.sampler,
                                &self.shared_resources.clamp_sampler,
                            );
                        }
                        self.light_attenuation_target = None;
                    }
                }
            }

            if let Some(target) = self.light_attenuation_target.as_ref() {
                let mut resolved = false;
                if ran_depth_prepass
                    && shadow_active
                    && let Some(inv_vp) = inv_vp_opt
                    && let Some(cached) = self.cached_encode_bgs.as_ref()
                {
                    let la_bytes = light_attenuation_uniform_bytes(
                        &inv_vp,
                        &shadow_vp,
                        eye,
                        eff_lighting.sun_direction,
                        scene_size,
                        shadow_params,
                    );
                    queue.write_buffer(&self.light_attenuation_uniform, 0, &la_bytes);
                    let mut lapass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("light_attenuation_pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &target.view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        ..Default::default()
                    });
                    lapass.set_pipeline(&self.shared_resources.light_attenuation_pipeline);
                    lapass.set_bind_group(0, &cached.light_attenuation_bg, &[]);
                    lapass.draw(0..3, 0..1);
                    resolved = true;
                }
                if !resolved {
                    let _clear_la = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("light_attenuation_clear"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &target.view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        ..Default::default()
                    });
                }
            }
        }

        // Snapshot active dynamic light spheres (capped at SM3_MAX_DYNAMIC_LIGHTS = 32) and
        // prepare the 4 cached additive dynamic-light pipelines BEFORE beginning Pass 2 so
        // SM3-rendered opaque/masked batches receive dynamic point & spot lights with tight AABB
        // culling and zero lock contention inside the render pass (`UNVERIFIED`).
        self.sm3_light_spheres_scratch.clear();
        let active_dyn_lights = self.dynamic_light_count.load(Ordering::Relaxed);
        let sm3_dyn_light_pipelines: Option<[wgpu::RenderPipeline; 4]> = if self.sm3_shaders_enabled
            && self.sm3_runtime.is_some()
            && active_dyn_lights > 0
            && self.instances.is_some()
        {
            if let Ok(cache) = self.light_cache.lock() {
                for &idx in cache.visible_indices.iter().take(SM3_MAX_DYNAMIC_LIGHTS) {
                    if let Some(l) = cache.cached_lights.get(idx)
                        && l.is_valid()
                    {
                        self.sm3_light_spheres_scratch.push((l.position, l.radius));
                    }
                }
            }
            if !self.sm3_light_spheres_scratch.is_empty() {
                Some([
                    self.shared_resources
                        .get_sm3_dynamic_lights_pipeline(false, false),
                    self.shared_resources
                        .get_sm3_dynamic_lights_pipeline(false, true),
                    self.shared_resources
                        .get_sm3_dynamic_lights_pipeline(true, false),
                    self.shared_resources
                        .get_sm3_dynamic_lights_pipeline(true, true),
                ])
            } else {
                None
            }
        } else {
            None
        };

        // Pass 2: Main HDR colour pass, loading the pre-filled reverse-Z depth buffer when the
        // opaque depth pre-pass ran.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: if ran_depth_prepass {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(0.0)
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            let draw = |pass: &mut wgpu::RenderPass<'_>,
                        bound: &mut Bound,
                        b: &GpuBatch,
                        range: std::ops::Range<u32>| {
                let (Some(mesh), Some(pipeline)) = (
                    self.meshes.get(b.key.mesh as usize),
                    self.pipelines
                        .get(&(b.pass, b.key.two_sided, b.key.mirrored)),
                ) else {
                    return;
                };
                let pipeline_key = (b.pass, b.key.two_sided, b.key.mirrored);
                if bound.pipeline != Some(pipeline_key) {
                    pass.set_pipeline(pipeline);
                    bound.pipeline = Some(pipeline_key);
                    bound.stats.pipeline_binds += 1;
                }
                let resolved_material = b
                    .key
                    .material
                    .filter(|&m| (m as usize) < self.material_groups.len());
                if bound.material != Some(resolved_material) {
                    let group = resolved_material
                        .and_then(|m| self.material_groups.get(m as usize))
                        .unwrap_or(&self.default_group);
                    pass.set_bind_group(1, group, &[]);
                    bound.material = Some(resolved_material);
                    bound.stats.material_binds += 1;
                }
                let resolved_lighting = b
                    .key
                    .lighting
                    .and_then(|l| self.lighting_slot_group.get(l as usize).copied());
                if bound.lighting != Some(resolved_lighting) {
                    let light_group = resolved_lighting
                        .and_then(|gid| self.lighting_groups.get(gid as usize))
                        .unwrap_or(&self.default_lighting);
                    pass.set_bind_group(2, light_group, &[]);
                    bound.lighting = Some(resolved_lighting);
                    bound.stats.lighting_binds += 1;
                }
                let resolved_vertex_light = b
                    .key
                    .lighting
                    .filter(|&l| self.vertex_lights.get(l as usize).and_then(Option::as_ref).is_some());
                if bound.vertex_light != Some(resolved_vertex_light) {
                    match resolved_vertex_light
                        .and_then(|l| self.vertex_lights.get(l as usize))
                        .and_then(Option::as_ref)
                    {
                        Some(slice) => {
                            let vl = self.vertex_light_arenas[slice.arena].slice(slice.range.clone());
                            pass.set_vertex_buffer(2, vl);
                        }
                        None => {
                            pass.set_vertex_buffer(2, self.zero_light.slice(..));
                        }
                    }
                    bound.vertex_light = Some(resolved_vertex_light);
                    bound.stats.vertex_light_binds += 1;
                }
                if bound.mesh != Some(b.key.mesh) {
                    let vslice = self.vertex_arenas[mesh.vertices.arena].slice(mesh.vertices.range.clone());
                    let islice = self.index_arenas[mesh.indices.arena].slice(mesh.indices.range.clone());
                    pass.set_vertex_buffer(0, vslice);
                    pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                    bound.mesh = Some(b.key.mesh);
                    bound.stats.mesh_binds += 1;
                }
                let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) else {
                    return;
                };
                let first = b.first_index;
                pass.draw_indexed(
                    first..first + b.index_count,
                    0,
                    base + range.start..base + range.end,
                );
            };
            if let Some(instances) = &self.instances {
                pass.set_bind_group(0, &self.globals_group, &[]);
                // The instance buffer is bound once and each batch addressed by its first instance; pipelines,
                // bind groups, and vertex/index buffers are only bound when they change from the previous
                // visible draw (batches are sorted by pass, pipeline state, material, lighting, and mesh).
                pass.set_vertex_buffer(1, instances.slice(..));
                let mut bound = Bound::default();
                let sm3_active = if self.sm3_shaders_enabled {
                    self.sm3_runtime.as_ref()
                } else {
                    None
                };
                let mut in_sm3_mode = false;
                let mut draw_batch =
                    |pass: &mut wgpu::RenderPass<'_>, bound: &mut Bound, batch_idx: usize| {
                        let b = &self.batches[batch_idx];
                        if let Some(sm3) = sm3_active
                            && let Some(sm3_draw) = sm3.basepass(batch_idx)
                        {
                            let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                                return;
                            };
                            let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) else {
                                return;
                            };
                            if !in_sm3_mode {
                                pass.set_bind_group(2, &self.globals_group, &[]);
                                bound.pipeline = None;
                                bound.material = None;
                                bound.lighting = None;
                                in_sm3_mode = true;
                            }
                            pass.set_pipeline(&sm3_draw.pipeline.pipeline);
                            pass.set_bind_group(0, &sm3_draw.uniform_group, &[]);
                            pass.set_bind_group(1, &sm3_draw.sampler_group, &[]);
                            bound.stats.pipeline_binds += 1;
                            bound.stats.material_binds += 1;
                            let resolved_vertex_light = b.key.lighting.filter(|&l| {
                                self.vertex_lights
                                    .get(l as usize)
                                    .and_then(Option::as_ref)
                                    .is_some()
                            });
                            if bound.vertex_light != Some(resolved_vertex_light) {
                                match resolved_vertex_light
                                    .and_then(|l| self.vertex_lights.get(l as usize))
                                    .and_then(Option::as_ref)
                                {
                                    Some(slice) => {
                                        let vl = self.vertex_light_arenas[slice.arena]
                                            .slice(slice.range.clone());
                                        pass.set_vertex_buffer(2, vl);
                                    }
                                    None => {
                                        pass.set_vertex_buffer(2, self.zero_light.slice(..));
                                    }
                                }
                                bound.vertex_light = Some(resolved_vertex_light);
                                bound.stats.vertex_light_binds += 1;
                            }
                            if bound.mesh != Some(b.key.mesh) {
                                let vslice = self.vertex_arenas[mesh.vertices.arena]
                                    .slice(mesh.vertices.range.clone());
                                let islice = self.index_arenas[mesh.indices.arena]
                                    .slice(mesh.indices.range.clone());
                                pass.set_vertex_buffer(0, vslice);
                                pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                                bound.mesh = Some(b.key.mesh);
                                bound.stats.mesh_binds += 1;
                            }
                            let first = b.first_index;
                            pass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                            if sun_peak.is_finite()
                                && sun_peak > 1e-4
                                && let Some(sun_draw) = sm3.additive_sun(batch_idx)
                            {
                                pass.set_pipeline(&sun_draw.pipeline.pipeline);
                                pass.set_bind_group(0, &sun_draw.uniform_group, &[]);
                                pass.set_bind_group(1, &sun_draw.sampler_group, &[]);
                                pass.draw_indexed(
                                    first..first + b.index_count,
                                    0,
                                    base..base + b.instances,
                                );
                            }
                        } else {
                            if in_sm3_mode {
                                pass.set_bind_group(0, &self.globals_group, &[]);
                                bound.pipeline = None;
                                bound.material = None;
                                bound.lighting = None;
                                in_sm3_mode = false;
                            }
                            draw(pass, bound, b, 0..b.instances);
                        }
                    };
                for &batch_idx in &self.sky_visible_scratch {
                    draw_batch(&mut pass, &mut bound, batch_idx);
                }
                for &batch_idx in &self.opaque_visible_scratch {
                    draw_batch(&mut pass, &mut bound, batch_idx);
                }
                for &batch_idx in &self.masked_visible_scratch {
                    draw_batch(&mut pass, &mut bound, batch_idx);
                }
                // Bounded additive point & spot lights composited onto HDR SceneColor for every
                // SM3-rendered opaque/masked batch whose AABB intersects an active dynamic light.
                if let (Some(sm3), Some(dl_pipes)) = (sm3_active, sm3_dyn_light_pipelines.as_ref()) {
                    let mut dl_globals_bound = false;
                    let mut dl_pipe_idx: Option<usize> = None;
                    let mut dl_mat: Option<Option<u32>> = None;
                    let mut dl_mesh: Option<u32> = None;
                    for &batch_idx in self
                        .opaque_visible_scratch
                        .iter()
                        .chain(self.masked_visible_scratch.iter())
                    {
                        if sm3.basepass(batch_idx).is_none() {
                            continue;
                        }
                        let b = &self.batches[batch_idx];
                        if let Some((min, max)) = b.bounds
                            && !self
                                .sm3_light_spheres_scratch
                                .iter()
                                .any(|&(c, r)| aabb_intersects_sphere(min, max, c, r))
                        {
                            continue;
                        }
                        let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                            continue;
                        };
                        let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) else {
                            continue;
                        };
                        if !dl_globals_bound {
                            pass.set_bind_group(0, &self.globals_group, &[]);
                            pass.set_bind_group(2, &self.default_lighting, &[]);
                            pass.set_vertex_buffer(2, self.zero_light.slice(..));
                            dl_globals_bound = true;
                        }
                        let pidx =
                            (usize::from(b.key.two_sided) << 1) | usize::from(b.key.mirrored);
                        if dl_pipe_idx != Some(pidx) {
                            pass.set_pipeline(&dl_pipes[pidx]);
                            dl_pipe_idx = Some(pidx);
                        }
                        let resolved_mat = b
                            .key
                            .material
                            .filter(|&m| (m as usize) < self.material_groups.len());
                        if dl_mat != Some(resolved_mat) {
                            let group = resolved_mat
                                .and_then(|m| self.material_groups.get(m as usize))
                                .unwrap_or(&self.default_group);
                            pass.set_bind_group(1, group, &[]);
                            dl_mat = Some(resolved_mat);
                        }
                        if dl_mesh != Some(b.key.mesh) {
                            let vslice = self.vertex_arenas[mesh.vertices.arena]
                                .slice(mesh.vertices.range.clone());
                            let islice = self.index_arenas[mesh.indices.arena]
                                .slice(mesh.indices.range.clone());
                            pass.set_vertex_buffer(0, vslice);
                            pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                            dl_mesh = Some(b.key.mesh);
                        }
                        let first = b.first_index;
                        pass.draw_indexed(
                            first..first + b.index_count,
                            0,
                            base..base + b.instances,
                        );
                    }
                }
                state_binds.pipeline_binds += bound.stats.pipeline_binds;
                state_binds.material_binds += bound.stats.material_binds;
                state_binds.lighting_binds += bound.stats.lighting_binds;
                state_binds.vertex_light_binds += bound.stats.vertex_light_binds;
                state_binds.mesh_binds += bound.stats.mesh_binds;
            }
            // Opaque terrain and BSP geometry share the reverse-Z depth buffer, camera, lighting, and distance fog.
            if let Some(terrain) = &self.terrain {
                terrain.draw_prepared(&mut pass);
            }
            if let Some(bsp) = &self.bsp {
                bsp.draw_bound(&mut pass);
            }
            // The world objects drawn by the caller (encode_with) — opaque pawns & world actors.
            world(&mut pass);
        }

        // Pass 3: Exact BL2 fullscreen `HeightFog` pass (disjoint slabs, sharp ceiling, view-space
        // SceneDepth, ExtinctionDistance -> T=0, 1/ln(2) inscattering) composited BEFORE
        // Translucency/BorealisMesh and BEFORE post-fog `EdgeDetectionPostProcessEffect_0` /
        // `UberPostProcess` (matching BL2's `WillowScenePostProcess` order so mid-distance
        // silhouettes like glacier cliffs and wreck ribs keep crisp `#000000` comic ink instead
        // of being washed out to pale blue by `HeightFog_0`).
        if use_fullscreen_fog
            && let Some(inv_vp) = inv_vp_opt
            && let Some(cached) = self.cached_encode_bgs.as_ref()
        {
            let fog_bytes = height_fog_uniform_bytes(
                &inv_vp,
                eye,
                cam_fwd_f32,
                scene_size,
                crate::camera::NEAR,
                &eff_lighting,
            );
            queue.write_buffer(&self.height_fog_uniform, 0, &fog_bytes);
            let mut fpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fullscreen_height_fog"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            fpass.set_pipeline(&self.shared_resources.height_fog_pipeline);
            fpass.set_bind_group(0, &cached.height_fog_bg, &[]);
            fpass.draw(0..3, 0..1);
        }

        // Pass 4.5: Opaque `SceneColorCopy` & `SceneDepthCopy` resolve pass executed before
        // Pass 5 (`scene_blended`) whenever any bound translucent/additive/modulate SM3 shader
        // declares `SceneColorTexture` or `SceneDepthTexture` (refraction, shields, ice, water,
        // soft fogsheets; **UNVERIFIED** against live `Borderlands2.exe`).
        if self.sm3_shaders_enabled
            && !self.blended_scratch.is_empty()
            && scene_size.0 > 0
            && scene_size.1 > 0
            && self
                .sm3_runtime
                .as_ref()
                .is_some_and(|sm3| sm3.scene_copy_binding_count() > 0)
        {
            let needs_copy_alloc = self
                .scene_copy_targets
                .as_ref()
                .is_none_or(|t| t.size != scene_size);
            if needs_copy_alloc {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let make_copy_tex = |label: &'static str| {
                    let tex = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: scene_size.0,
                            height: scene_size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: SCENE_HDR_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    });
                    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                    (tex, view)
                };
                let (color_tex, color_view) = make_copy_tex("sm3 scene color copy");
                let (depth_tex, depth_view) = make_copy_tex("sm3 scene depth copy");
                let err = crate::executor::block_on(scope.pop());
                if let Some(e) = err {
                    eprintln!("render: scene_copy texture validation error: {e}");
                    if let Some(sm3) = self.sm3_runtime.as_mut() {
                        let fallback_views = Sm3ViewportViews {
                            light_attenuation: self
                                .light_attenuation_target
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.view),
                            scene_color: &self.shared_resources.grey,
                            scene_depth: &self.shared_resources.white_linear,
                        };
                        let _ = sm3.rebind_viewport_targets(
                            device,
                            &fallback_views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        );
                    }
                    self.scene_copy_targets = None;
                } else {
                    let rebound = self.sm3_runtime.as_mut().is_none_or(|sm3| {
                        let views = Sm3ViewportViews {
                            light_attenuation: self
                                .light_attenuation_target
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.view),
                            scene_color: &color_view,
                            scene_depth: &depth_view,
                        };
                        sm3.rebind_viewport_targets(
                            device,
                            &views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        )
                    });
                    if rebound {
                        self.scene_copy_targets = Some(SceneCopyTargets {
                            size: scene_size,
                            _color_texture: color_tex,
                            color_view,
                            _depth_texture: depth_tex,
                            depth_view,
                        });
                    } else {
                        if let Some(sm3) = self.sm3_runtime.as_mut() {
                            let fallback_views = Sm3ViewportViews {
                                light_attenuation: self
                                    .light_attenuation_target
                                    .as_ref()
                                    .map_or(&self.shared_resources.white_linear, |t| &t.view),
                                scene_color: &self.shared_resources.grey,
                                scene_depth: &self.shared_resources.white_linear,
                            };
                            let _ = sm3.rebind_viewport_targets(
                                device,
                                &fallback_views,
                                &self.shared_resources.sampler,
                                &self.shared_resources.clamp_sampler,
                            );
                        }
                        self.scene_copy_targets = None;
                    }
                }
            }

            if let Some(copy_targets) = self.scene_copy_targets.as_ref()
                && let Some(cached) = self.cached_encode_bgs.as_ref()
            {
                let copy_bytes = scene_copy_uniform_bytes(crate::camera::NEAR, scene_size);
                queue.write_buffer(&self.scene_copy_uniform, 0, &copy_bytes);
                let mut cpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene_color_depth_copy_pass"),
                    color_attachments: &[
                        Some(wgpu::RenderPassColorAttachment {
                            view: &copy_targets.color_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                        Some(wgpu::RenderPassColorAttachment {
                            view: &copy_targets.depth_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                    ],
                    depth_stencil_attachment: None,
                    ..Default::default()
                });
                cpass.set_pipeline(&self.shared_resources.scene_copy_pipeline);
                cpass.set_bind_group(0, &cached.scene_copy_bg, &[]);
                cpass.draw(0..3, 0..1);
            }
        }

        // Pass 5: Blended batches (Translucent, Additive, Modulate, BorealisMesh) back-to-front
        // depth-tested against opaque depth AFTER pre-fog EdgeApply & fullscreen HeightFog.
        if let Some(instances) = &self.instances
            && !self.blended_scratch.is_empty()
        {
            let mut bpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_blended"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            bpass.set_bind_group(0, &self.globals_group, &[]);
            bpass.set_vertex_buffer(1, instances.slice(..));
            let mut bound = Bound::default();
            let sm3_active = if self.sm3_shaders_enabled {
                self.sm3_runtime.as_ref()
            } else {
                None
            };
            let mut in_sm3_mode = false;
            for (i, k) in back_to_front(&self.blended_scratch, eye) {
                if let Some(b) = self.batches.get(i) {
                    if let Some(sm3) = sm3_active
                        && let Some(sm3_draw) = sm3.basepass(i)
                    {
                        let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                            continue;
                        };
                        if !in_sm3_mode {
                            bpass.set_bind_group(2, &self.globals_group, &[]);
                            bound.pipeline = None;
                            bound.material = None;
                            bound.lighting = None;
                            in_sm3_mode = true;
                        }
                        bpass.set_pipeline(&sm3_draw.pipeline.pipeline);
                        bpass.set_bind_group(0, &sm3_draw.uniform_group, &[]);
                        bpass.set_bind_group(1, &sm3_draw.sampler_group, &[]);
                        bound.stats.pipeline_binds += 1;
                        bound.stats.material_binds += 1;
                        let resolved_vertex_light = b.key.lighting.filter(|&l| {
                            self.vertex_lights
                                .get(l as usize)
                                .and_then(Option::as_ref)
                                .is_some()
                        });
                        if bound.vertex_light != Some(resolved_vertex_light) {
                            match resolved_vertex_light
                                .and_then(|l| self.vertex_lights.get(l as usize))
                                .and_then(Option::as_ref)
                            {
                                Some(slice) => {
                                    let vl = self.vertex_light_arenas[slice.arena]
                                        .slice(slice.range.clone());
                                    bpass.set_vertex_buffer(2, vl);
                                }
                                None => {
                                    bpass.set_vertex_buffer(2, self.zero_light.slice(..));
                                }
                            }
                            bound.vertex_light = Some(resolved_vertex_light);
                            bound.stats.vertex_light_binds += 1;
                        }
                        if bound.mesh != Some(b.key.mesh) {
                            let vslice = self.vertex_arenas[mesh.vertices.arena]
                                .slice(mesh.vertices.range.clone());
                            let islice = self.index_arenas[mesh.indices.arena]
                                .slice(mesh.indices.range.clone());
                            bpass.set_vertex_buffer(0, vslice);
                            bpass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                            bound.mesh = Some(b.key.mesh);
                            bound.stats.mesh_binds += 1;
                        }
                        if let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) {
                            let first = b.first_index;
                            bpass.draw_indexed(first..first + b.index_count, 0, base + k..base + k + 1);
                            visible_blended += 1;
                        }
                        continue;
                    }
                    if in_sm3_mode {
                        bpass.set_bind_group(0, &self.globals_group, &[]);
                        bound.pipeline = None;
                        bound.material = None;
                        bound.lighting = None;
                        in_sm3_mode = false;
                    }
                    let (Some(mesh), Some(pipeline)) = (
                        self.meshes.get(b.key.mesh as usize),
                        self.pipelines
                            .get(&(b.pass, b.key.two_sided, b.key.mirrored)),
                    ) else {
                        continue;
                    };
                    let pipeline_key = (b.pass, b.key.two_sided, b.key.mirrored);
                    if bound.pipeline != Some(pipeline_key) {
                        bpass.set_pipeline(pipeline);
                        bound.pipeline = Some(pipeline_key);
                        bound.stats.pipeline_binds += 1;
                    }
                    let resolved_material = b
                        .key
                        .material
                        .filter(|&m| (m as usize) < self.material_groups.len());
                    if bound.material != Some(resolved_material) {
                        let group = resolved_material
                            .and_then(|m| self.material_groups.get(m as usize))
                            .unwrap_or(&self.default_group);
                        bpass.set_bind_group(1, group, &[]);
                        bound.material = Some(resolved_material);
                        bound.stats.material_binds += 1;
                    }
                    let resolved_lighting = b
                        .key
                        .lighting
                        .and_then(|l| self.lighting_slot_group.get(l as usize).copied());
                    if bound.lighting != Some(resolved_lighting) {
                        let light_group = resolved_lighting
                            .and_then(|gid| self.lighting_groups.get(gid as usize))
                            .unwrap_or(&self.default_lighting);
                        bpass.set_bind_group(2, light_group, &[]);
                        bound.lighting = Some(resolved_lighting);
                        bound.stats.lighting_binds += 1;
                    }
                    let resolved_vertex_light = b
                        .key
                        .lighting
                        .filter(|&l| self.vertex_lights.get(l as usize).and_then(Option::as_ref).is_some());
                    if bound.vertex_light != Some(resolved_vertex_light) {
                        match resolved_vertex_light
                            .and_then(|l| self.vertex_lights.get(l as usize))
                            .and_then(Option::as_ref)
                        {
                            Some(slice) => {
                                let vl = self.vertex_light_arenas[slice.arena].slice(slice.range.clone());
                                bpass.set_vertex_buffer(2, vl);
                            }
                            None => {
                                bpass.set_vertex_buffer(2, self.zero_light.slice(..));
                            }
                        }
                        bound.vertex_light = Some(resolved_vertex_light);
                        bound.stats.vertex_light_binds += 1;
                    }
                    if bound.mesh != Some(b.key.mesh) {
                        let vslice = self.vertex_arenas[mesh.vertices.arena].slice(mesh.vertices.range.clone());
                        let islice = self.index_arenas[mesh.indices.arena].slice(mesh.indices.range.clone());
                        bpass.set_vertex_buffer(0, vslice);
                        bpass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                        bound.mesh = Some(b.key.mesh);
                        bound.stats.mesh_binds += 1;
                    }
                    if let Ok(base) = u32::try_from(b.instance_offset / INSTANCE_BYTES) {
                        let first = b.first_index;
                        bpass.draw_indexed(
                            first..first + b.index_count,
                            0,
                            base + k..base + k + 1,
                        );
                        visible_blended += 1;
                    }
                }
            }
            state_binds.pipeline_binds += bound.stats.pipeline_binds;
            state_binds.material_binds += bound.stats.material_binds;
            state_binds.lighting_binds += bound.stats.lighting_binds;
            state_binds.vertex_light_binds += bound.stats.vertex_light_binds;
            state_binds.mesh_binds += bound.stats.mesh_binds;
        }

        self.last_depth_prepass_draws = depth_prepass_draws;
        self.last_visible_draws = visible_draws;
        self.last_culled_draws = culled_draws;
        self.last_visible_blended = visible_blended;
        self.last_culled_blended = culled_blended;
        self.last_state_binds = state_binds;

        // Allow caller-supplied HDR viewmodel rendering onto the HDR scene attachment before resolve,
        // followed by exact post-fog world `EdgeDetectionPostProcessEffect_0` (applied AFTER
        // `HeightFog` and BEFORE `UberPostProcess` tonemap/LUT, matching BL2's `WillowScenePostProcess`
        // order so mid-distance silhouettes stay crisp `#000000` black with `FarDist = 65000.0`)
        // and foreground DPG two-sided `EdgeApply` when viewmodel depth is provided.
        let world_ink_strength = self.postprocess.config().ink_strength;
        if run_world_edge
            && world_ink_strength > 0.0
            && let Some(cached) = self.cached_encode_bgs.as_ref()
        {
            let edge_bytes = edge_apply_uniform_bytes(
                scene_size.0,
                scene_size.1,
                crate::camera::NEAR,
                false,
                world_ink_strength,
            );
            queue.write_buffer(&self.edge_apply_world_uniform, 0, &edge_bytes);
            let mut epass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post_fog_edge_apply"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            epass.set_pipeline(&self.shared_resources.edge_apply_pipeline);
            epass.set_bind_group(0, &cached.edge_apply_world_bg, &[]);
            epass.draw(0..3, 0..1);
        }
        let returned_vm_depth = viewmodel_pass(encoder, &scene_color_view);
        let fallback_vm_depth = self.pending_vm_depth.take();
        let vm_depth = returned_vm_depth.or(fallback_vm_depth);
        if vm_depth.is_none() {
            self.cached_vm_edge_bg = None;
        }
        if run_world_edge
            && world_ink_strength > 0.0
            && let Some(ref vmd) = vm_depth
        {
            let fg_bytes = edge_apply_uniform_bytes(
                scene_size.0,
                scene_size.1,
                crate::ink::WILLOW_FOREGROUND_INK_NEAR_UU,
                true,
                world_ink_strength,
            );
            queue.write_buffer(&self.edge_apply_fg_uniform, 0, &fg_bytes);
            if self
                .cached_vm_edge_bg
                .as_ref()
                .is_none_or(|c| c.vm_depth_view != *vmd)
            {
                let fg_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("foreground edge apply (cached)"),
                    layout: &self.shared_resources.edge_apply_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(vmd),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.edge_apply_fg_uniform.as_entire_binding(),
                        },
                    ],
                });
                self.cached_vm_edge_bg = Some(CachedVmEdgeBindGroup {
                    vm_depth_view: vmd.clone(),
                    bind_group: fg_bg,
                });
            }
            if let Some(cached_vm) = self.cached_vm_edge_bg.as_ref() {
                let mut fgpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("foreground_edge_apply"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &scene_color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    ..Default::default()
                });
                fgpass.set_pipeline(&self.shared_resources.edge_apply_pipeline);
                fgpass.set_bind_group(0, &cached_vm.bind_group, &[]);
                fgpass.draw(0..3, 0..1);
            }
        }

        // World comic ink now runs post-fog via `post_fog_edge_apply` (or inside `PostProcessPass`
        // when `edge_apply_pipeline` is bypassed); keep `ink_applied_pre_fog = false` and prevent
        // duplicate ink in `fs_resolve` while honoring `DebugPassMode`.
        let prev_ink = self.postprocess.config().ink_strength;
        let prev_hdr = self.postprocess.config().hdr_enabled;
        let prev_pre_fog = self.postprocess.ink_applied_pre_fog();
        self.postprocess.set_ink_applied_pre_fog(false);
        self.postprocess.config_mut().ink_strength = 0.0;
        self.postprocess.config_mut().hdr_enabled = run_uber_post;
        self.postprocess.encode_resolve_with_backdrop_and_vm_depth(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            crate::camera::NEAR,
            backdrop,
            vm_depth.as_ref(),
        );
        self.postprocess.set_ink_applied_pre_fog(prev_pre_fog);
        self.postprocess.config_mut().ink_strength = prev_ink;
        self.postprocess.config_mut().hdr_enabled = prev_hdr;
    }

    /// Draws one frame into a texture of its own and reads it back: `width` x `height` RGBA bytes, rows top first.
    pub fn capture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
    ) -> Result<Vec<u8>, String> {
        let (width, height) = size;
        let bgra = capture_order(self.format)
            .ok_or_else(|| format!("no capture conversion for {:?}", self.format))?;
        let companion_fmt = crate::ui::non_srgb_companion_format(self.format);
        let capture_view_formats: &[wgpu::TextureFormat] = if companion_fmt != self.format {
            std::slice::from_ref(&companion_fmt)
        } else {
            &[]
        };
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
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: capture_view_formats,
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
        self.encode(device, queue, &mut encoder, &view, size, view_proj, eye);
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
        let outcome = mapped
            .lock()
            .map_err(|_| "the capture callback panicked")?
            .take();
        match outcome {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err("the capture buffer was not mapped".into()),
        }
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
        for y in 0..u64::from(height) {
            let start = (y * padded) as usize;
            for px in data[start..start + row as usize].chunks_exact(4) {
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
}

/// An RGBA texture with the given mip levels (largest first), sRGB for colour or linear for data.
fn upload_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    levels: &[(u32, u32, &[u8])],
    srgb: bool,
) -> wgpu::Texture {
    let (width, height) = levels.first().map_or((1, 1), |l| (l.0, l.1));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("diffuse"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: u32::try_from(levels.len().max(1)).unwrap_or(1),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, (w, h, rgba)) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: u32::try_from(level).unwrap_or(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(*h),
            },
            wgpu::Extent3d {
                width: *w,
                height: *h,
                depth_or_array_layers: 1,
            },
        );
    }
    texture
}

fn wgpu_bc_format(format: CompressedFormat, srgb: bool) -> Option<wgpu::TextureFormat> {
    match (format, srgb) {
        (CompressedFormat::Bc1, true) => Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb),
        (CompressedFormat::Bc1, false) => Some(wgpu::TextureFormat::Bc1RgbaUnorm),
        (CompressedFormat::Bc3, true) => Some(wgpu::TextureFormat::Bc3RgbaUnormSrgb),
        (CompressedFormat::Bc3, false) => Some(wgpu::TextureFormat::Bc3RgbaUnorm),
        _ => None,
    }
}

// ----------------------------------------------------------------------------------------------- the window hook

/// What a renderer plugged into the frame loop of [`crate::app`] does. The loop calls [`Drawer::attach`] once the
/// device exists, [`Drawer::encode`] for each frame instead of its clear, and passes window and mouse events on.
pub trait Drawer {
    /// The window's inner size in physical pixels, when the drawer wants one (a timing run at 1920 x 1080).
    fn window_size(&self) -> Option<(u32, u32)> {
        None
    }
    fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String>;
    fn window_event(&mut self, event: &winit::event::WindowEvent);
    /// The simulation's snapshot of this frame, before [`Drawer::encode`] (lane H4-PLAY: the play mode's view comes
    /// this way). The default ignores it.
    fn snapshot(&mut self, _snapshot: &crate::sim::Snapshot) {}
    /// Raw mouse motion in pixels (right and down positive).
    fn mouse_motion(&mut self, dx: f64, dy: f64);
    /// Encodes the frame into `target` of `size`, `dt` after the last one.
    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String>;
    /// After each presented frame.
    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String>;
}

/// What a [`SceneDrawer`] measured, shared with the caller through an `Rc`.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct DrawReport {
    /// From `attach` start to the end of the upload.
    pub upload_time: Duration,
    pub upload: UploadStats,
    pub draw_calls: usize,
    /// Blended instances, each drawn on its own in back-to-front order.
    pub blended_instances: usize,
    /// Uploaded terrain meshes and triangles (lane V4).
    pub terrain_meshes: usize,
    pub terrain_triangles: usize,
    /// Uploaded BSP surface batches and triangles (lane V4).
    pub bsp_batches: usize,
    pub bsp_triangles: u64,
    /// Active dynamic point/spot lights uploaded (lane V4).
    pub dynamic_lights: usize,
    /// Intervals between successive presents.
    pub intervals: Vec<Duration>,
    /// Where a screenshot was written, or why it was not.
    pub screenshot: Option<Result<PathBuf, String>>,
    pub size: Option<(u32, u32)>,
}

impl DrawReport {
    /// The `q`-quantile (0..=1) of the intervals by the nearest-rank rule, or `None` with no interval.
    pub fn quantile(&self, q: f64) -> Option<Duration> {
        let mut sorted = self.intervals.clone();
        sorted.sort_unstable();
        if sorted.is_empty() || !(0.0..=1.0).contains(&q) {
            return None;
        }
        let rank = ow_core::num::trunc_i32_f64(q * sorted.len() as f64 + 0.999_999);
        let index = usize::try_from(rank).unwrap_or(0).clamp(1, sorted.len()) - 1;
        sorted.get(index).copied()
    }
}

/// A [`DrawPlan`] in the window, seen by a [`FlyCamera`].
pub struct SceneDrawer {
    plan: Option<DrawPlan>,
    lighting: Lighting,
    post_process: Option<PostProcessSettings>,
    post_process_lut: Option<TextureAsset>,
    dynamic_lights: Vec<DynamicLight>,
    terrain_meshes: Vec<TerrainMesh>,
    terrain_sm3_data: Option<Vec<Vec<Option<crate::draw::Sm3MaterialData>>>>,
    bsp_batches: Vec<BspSurfaceBatch>,
    bsp_materials: DetMap<String, BspMaterialPaths>,
    textures: TextureSource,
    gpu_textures: Option<GpuTextureSource>,
    device_type: Option<wgpu::DeviceType>,
    renderer: Option<SceneRenderer>,
    camera: FlyCamera,
    controls: Controls,
    size: Option<(u32, u32)>,
    /// The window size asked for.
    window: Option<(u32, u32)>,
    /// Write a screenshot after this many presented frames, to this file.
    screenshot: Option<(u64, PathBuf)>,
    presented: u64,
    last_present: Option<Instant>,
    report: Rc<RefCell<DrawReport>>,
}

impl SceneDrawer {
    pub fn new(
        plan: DrawPlan,
        lighting: Lighting,
        textures: TextureSource,
        camera: FlyCamera,
        window: Option<(u32, u32)>,
        screenshot: Option<(u64, PathBuf)>,
        report: Rc<RefCell<DrawReport>>,
    ) -> SceneDrawer {
        SceneDrawer {
            plan: Some(plan),
            lighting,
            post_process: None,
            post_process_lut: None,
            dynamic_lights: Vec::new(),
            terrain_meshes: Vec::new(),
            terrain_sm3_data: None,
            bsp_batches: Vec::new(),
            bsp_materials: DetMap::new(),
            textures,
            gpu_textures: None,
            device_type: None,
            renderer: None,
            camera,
            controls: Controls::default(),
            size: None,
            window,
            screenshot,
            presented: 0,
            last_present: None,
            report,
        }
    }

    /// Provides a GPU-native texture source (BC1/BC3 compressed blocks or RGBA8) for [`SceneRenderer`] upload.
    pub fn with_gpu_textures(mut self, gpu_textures: GpuTextureSource) -> SceneDrawer {
        self.gpu_textures = Some(gpu_textures);
        self
    }

    /// Configures GPU-tier performance budgets (dynamic light cap and tiny-detail culling threshold)
    /// from the adapter's [`wgpu::DeviceType`] (**UNVERIFIED** host performance profiles).
    pub fn with_device_type(mut self, device_type: wgpu::DeviceType) -> SceneDrawer {
        self.device_type = Some(device_type);
        self
    }

    /// Configures decoded level post-process settings and optional 256x16 colour-grading LUT (lane VP1).
    pub fn with_post_process(
        mut self,
        settings: Option<PostProcessSettings>,
        lut: Option<TextureAsset>,
    ) -> SceneDrawer {
        self.post_process = settings;
        self.post_process_lut = lut;
        self
    }

    /// Uploads dynamic point and spot lights alongside the scene (lane V4).
    pub fn with_dynamic_lights(mut self, lights: Vec<DynamicLight>) -> SceneDrawer {
        self.dynamic_lights = lights;
        self
    }

    /// Uploads decoded terrain meshes into a [`TerrainRenderer`] drawn in the main scene pass (lane V4).
    pub fn with_terrain(mut self, meshes: Vec<TerrainMesh>) -> SceneDrawer {
        self.terrain_meshes = meshes;
        self
    }

    /// Supplies per-`(mesh, layer)` cooked [`crate::draw::Sm3MaterialData`] so [`SceneDrawer`] binds
    /// multi-texture `FTerrainVertexFactory` SM3 shaders with real cooked secondary textures (`UNVERIFIED`).
    pub fn with_terrain_sm3_data(
        mut self,
        data: Vec<Vec<Option<crate::draw::Sm3MaterialData>>>,
    ) -> SceneDrawer {
        self.terrain_sm3_data = Some(data);
        self
    }

    /// Uploads decoded BSP surface batches and their pre-resolved material paths into a [`BspRenderer`] drawn in
    /// the main scene pass (lane V4).
    pub fn with_bsp(
        mut self,
        batches: Vec<BspSurfaceBatch>,
        materials: DetMap<String, BspMaterialPaths>,
    ) -> SceneDrawer {
        self.bsp_batches = batches;
        self.bsp_materials = materials;
        self
    }

    fn key(&mut self, code: winit::keyboard::KeyCode, down: bool) {
        use winit::keyboard::KeyCode;
        let c = &mut self.controls;
        match code {
            KeyCode::KeyW => c.forward = down,
            KeyCode::KeyS => c.back = down,
            KeyCode::KeyA => c.left = down,
            KeyCode::KeyD => c.right = down,
            KeyCode::KeyQ => c.down = down,
            KeyCode::KeyE => c.up = down,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => c.fast = down,
            _ => {}
        }
    }
}

impl Drawer for SceneDrawer {
    fn window_size(&self) -> Option<(u32, u32)> {
        self.window
    }

    fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let started = Instant::now();
        let plan = self.plan.take().ok_or("the scene is attached already")?;
        let mut renderer = if let Some(gpu_textures) = &mut self.gpu_textures {
            SceneRenderer::new_with_gpu_textures(
                device,
                queue,
                format,
                &plan,
                self.lighting,
                gpu_textures,
            )?
        } else {
            SceneRenderer::new(
                device,
                queue,
                format,
                &plan,
                self.lighting,
                &mut self.textures,
            )?
        };
        if let Some(device_type) = self.device_type {
            renderer.configure_for_device_type(device_type);
        }
        renderer.set_post_process(
            device,
            queue,
            self.post_process.clone().unwrap_or_default(),
            self.post_process_lut.as_ref(),
        );
        if !self.dynamic_lights.is_empty() {
            renderer.set_dynamic_lights(queue, &self.dynamic_lights);
        }
        let scene_fmt = renderer.scene_color_format();
        let terrain_meshes = std::mem::take(&mut self.terrain_meshes);
        let terrain_sm3_data = self.terrain_sm3_data.take();
        let (uploaded_terrain_meshes, uploaded_terrain_tris) = if !terrain_meshes.is_empty() {
            let terrain = TerrainRenderer::from_meshes(
                device,
                queue,
                scene_fmt,
                &terrain_meshes,
                &mut self.textures,
            )
            .map_err(|e| format!("uploading terrain: {e}"))?;
            let stats = terrain.stats();
            renderer.set_terrain(Some(terrain));
            let textures = &mut self.textures;
            let mut sm3_tex_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();
            let _ = renderer.bind_terrain_sm3(
                device,
                queue,
                terrain_sm3_data.as_deref(),
                |path, srgb| {
                    let key = (path.to_string(), srgb);
                    if let Some(cached) = sm3_tex_cache.get(&key) {
                        return cached.clone();
                    }
                    let view = (textures)(path).ok().and_then(|asset| {
                        let mip = asset.mips.first()?;
                        if mip.width == 0
                            || mip.height == 0
                            || mip.rgba.len() < (mip.width as usize).saturating_mul(mip.height as usize).saturating_mul(4)
                        {
                            return None;
                        }
                        let tex_fmt = if srgb {
                            wgpu::TextureFormat::Rgba8UnormSrgb
                        } else {
                            wgpu::TextureFormat::Rgba8Unorm
                        };
                        let tex = device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("terrain sm3 secondary texture"),
                            size: wgpu::Extent3d {
                                width: mip.width,
                                height: mip.height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: tex_fmt,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        });
                        queue.write_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture: &tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &mip.rgba,
                            wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(mip.width.saturating_mul(4)),
                                rows_per_image: Some(mip.height),
                            },
                            wgpu::Extent3d {
                                width: mip.width,
                                height: mip.height,
                                depth_or_array_layers: 1,
                            },
                        );
                        Some(tex.create_view(&wgpu::TextureViewDescriptor::default()))
                    });
                    sm3_tex_cache.insert(key, view.clone());
                    view
                },
            );
            renderer.sync_terrain_dynamic_lights_and_twilight(queue);
            (stats.meshes, stats.triangles)
        } else {
            (0, 0)
        };
        let bsp_batches = std::mem::take(&mut self.bsp_batches);
        let bsp_materials = std::mem::take(&mut self.bsp_materials);
        let (uploaded_bsp_batches, uploaded_bsp_tris) = if !bsp_batches.is_empty() {
            let textures = &mut self.textures;
            let bsp = BspRenderer::from_batches(
                device,
                queue,
                scene_fmt,
                &bsp_batches,
                |mat_path| {
                    let paths = mat_path.and_then(|p| bsp_materials.get(p));
                    resolve_bsp_material_input(paths, textures)
                },
            )
            .map_err(|e| format!("uploading BSP: {e}"))?;
            let count = bsp.batch_count();
            let tris = bsp.triangle_count();
            renderer.set_bsp(Some(bsp));
            (count, tris)
        } else {
            (0, 0)
        };
        let mut report = self.report.borrow_mut();
        report.upload_time = started.elapsed();
        report.upload = renderer.upload;
        report.draw_calls = renderer.draw_calls();
        report.blended_instances = renderer.blended_instances();
        report.terrain_meshes = uploaded_terrain_meshes;
        report.terrain_triangles = uploaded_terrain_tris;
        report.bsp_batches = uploaded_bsp_batches;
        report.bsp_triangles = uploaded_bsp_tris;
        report.dynamic_lights = renderer.dynamic_light_count();
        self.renderer = Some(renderer);
        Ok(())
    }

    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        use winit::keyboard::PhysicalKey;
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => self.controls.look = *state == ElementState::Pressed,
            WindowEvent::Focused(false) => self.controls = Controls::default(),
            _ => {}
        }
    }

    fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.camera.turn(&self.controls, dx, dy);
    }

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        self.camera.advance(&self.controls, dt.as_secs_f32());
        self.size = Some(size);
        let view_proj = self
            .camera
            .view_projection(size.0, size.1)
            .ok_or("the camera's matrices are not finite")?;
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        renderer.encode(
            device,
            queue,
            encoder,
            target,
            size,
            &view_proj,
            self.camera.position,
        );
        Ok(())
    }

    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        let now = Instant::now();
        self.presented += 1;
        let mut report = self.report.borrow_mut();
        if let Some(last) = self.last_present {
            report.intervals.push(now.duration_since(last));
        }
        self.last_present = Some(now);
        report.size = self.size;
        if let (Some((frame, path)), Some(size)) = (&self.screenshot, self.size)
            && *frame == self.presented
        {
            let result = self
                .camera
                .view_projection(size.0, size.1)
                .ok_or_else(|| "the camera's matrices are not finite".to_string())
                .and_then(|vp| {
                    let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
                    renderer.capture(device, queue, size, &vp, self.camera.position)
                })
                .and_then(|rgba| {
                    ow_assets::png::encode(size.0, size.1, &rgba).map_err(|e| e.to_string())
                })
                .and_then(|png| {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(path, png).map_err(|e| e.to_string())?;
                    Ok(path.clone())
                });
            report.screenshot = Some(result);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wf4_tests {
    //! Lane WF4 unit tests for dynamic light GPU packing, WGSL shading constants, and frame-light merging
    //! (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::lighting::{
        DEFAULT_FALLOFF_EXPONENT, MAX_FALLOFF_EXPONENT, MIN_FALLOFF_EXPONENT, TransientLightPool,
        merge_frame_dynamic_lights,
    };

    #[test]
    fn pack_dynamic_lights_packs_spot_point_falloff_and_16byte_alignment() {
        assert_eq!(GPU_LIGHT_BYTES, 64);
        assert_eq!(GPU_LIGHT_BYTES % 16, 0);
        assert_eq!(LIGHTS_BUFFER_BYTES, (16 + MAX_DYNAMIC_LIGHTS * GPU_LIGHT_BYTES) as u64);

        let lights = vec![
            DynamicLight::point("Pt.CustomFalloff", [12.0, -34.0, 56.0], [1.0, 0.5, 0.25], 2.0, 250.0)
                .with_falloff_exponent(1.5),
            DynamicLight::spot(
                "Spot.CustomFalloff",
                [100.0, 200.0, 300.0],
                [0.0, 0.0, -4.0],
                [0.2, 0.6, 1.0],
                4.0,
                500.0,
                10.0,
                30.0,
            )
            .with_falloff_exponent(3.25),
            // Out-of-bounds falloff (valid > 0, > MAX_FALLOFF_EXPONENT) is clamped cleanly during pack.
            DynamicLight::point("Pt.HighFalloff", [0.0; 3], [0.5, 0.5, 0.5], 1.0, 100.0)
                .with_falloff_exponent(99.0),
            // Too-small positive falloff clamped to MIN_FALLOFF_EXPONENT.
            DynamicLight::point("Pt.LowFalloff", [0.0; 3], [0.5, 0.5, 0.5], 0.5, 100.0)
                .with_falloff_exponent(0.01),
            // Invalid lights skipped cleanly.
            DynamicLight::point("Pt.NanFalloff", [0.0; 3], [1.0; 3], 1.0, 100.0)
                .with_falloff_exponent(f32::NAN),
            DynamicLight::point("Pt.NegRadius", [0.0; 3], [1.0; 3], 1.0, -50.0),
        ];
        let (bytes, active) = pack_dynamic_lights(&lights);
        assert_eq!(bytes.len(), LIGHTS_BUFFER_BYTES as usize);
        assert_eq!(active, 4);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 4);

        let read_f32 = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        // Slot 0: Spot.CustomFalloff (score = 4.0 * 500 = 2000)
        let s0 = 16;
        assert_eq!([read_f32(s0), read_f32(s0 + 4), read_f32(s0 + 8)], [100.0, 200.0, 300.0]);
        assert!((read_f32(s0 + 12) - (1.0 / 500.0)).abs() < 1e-6);
        assert!((read_f32(s0 + 16) - 0.8).abs() < 1e-5);
        assert!((read_f32(s0 + 20) - 2.4).abs() < 1e-5);
        assert!((read_f32(s0 + 24) - 4.0).abs() < 1e-5);
        assert_eq!(read_f32(s0 + 28), 1.0); // spot kind
        assert!((read_f32(s0 + 40) - (-1.0)).abs() < 1e-5); // normalized -Z direction
        let expected_cos_outer = ow_core::num::cos_f64(30.0f64 * std::f64::consts::PI / 180.0) as f32;
        let expected_cos_inner = ow_core::num::cos_f64(10.0f64 * std::f64::consts::PI / 180.0) as f32;
        assert!((read_f32(s0 + 44) - expected_cos_outer).abs() < 1e-5);
        assert!((read_f32(s0 + 48) - expected_cos_inner).abs() < 1e-5);
        assert_eq!(read_f32(s0 + 52), 3.25); // cone_params.y = falloff_exponent

        // Slot 1: Pt.CustomFalloff (score = 2.0 * 250 = 500)
        let s1 = 16 + GPU_LIGHT_BYTES;
        assert_eq!([read_f32(s1), read_f32(s1 + 4), read_f32(s1 + 8)], [12.0, -34.0, 56.0]);
        assert!((read_f32(s1 + 12) - 0.004).abs() < 1e-6);
        assert_eq!(read_f32(s1 + 28), 0.0); // point kind
        assert_eq!(read_f32(s1 + 52), 1.5); // cone_params.y = falloff_exponent

        // Slot 2: Pt.HighFalloff (clamped to MAX_FALLOFF_EXPONENT)
        let s2 = 16 + 2 * GPU_LIGHT_BYTES;
        assert_eq!(read_f32(s2 + 52), MAX_FALLOFF_EXPONENT);

        // Slot 3: Pt.LowFalloff (clamped to MIN_FALLOFF_EXPONENT)
        let s3 = 16 + 3 * GPU_LIGHT_BYTES;
        assert_eq!(read_f32(s3 + 52), MIN_FALLOFF_EXPONENT);

        // Every packed float across all active entries is finite.
        for i in 0..active {
            let base = 16 + i * GPU_LIGHT_BYTES;
            for f_idx in 0..16 {
                assert!(read_f32(base + f_idx * 4).is_finite());
            }
        }
        assert_eq!(DEFAULT_FALLOFF_EXPONENT, 2.0);
    }

    #[test]
    fn scene_wgsl_shader_defines_smooth_point_spot_attenuation_and_aligned_structs() {
        assert!(SHADER.contains("struct GpuLight"));
        assert!(SHADER.contains("struct LightBuffer"));
        assert!(SHADER.contains("array<GpuLight, 128>"));
        assert!(SHADER.contains("pos_inv_radius: vec4<f32>"));
        assert!(SHADER.contains("color_kind: vec4<f32>"));
        assert!(SHADER.contains("dir_cos_outer: vec4<f32>"));
        assert!(SHADER.contains("cone_params: vec4<f32>"));
        assert!(SHADER.contains("1.0 - clamp(norm_d_sq, 0.0, 1.0)"));
        assert!(SHADER.contains("clamp(dl.cone_params.y, 0.25, 16.0)"));
        assert!(SHADER.contains("pow(max(base_atten, 1e-6), falloff)"));
        assert!(SHADER.contains("let cos_theta = dot(l_dir, -spot_dir);"));
        assert!(SHADER.contains("spot_atten = s * s;"));
        assert!(SHADER.contains("let reflect_dir = reflect(-view_dir, shaded_n);"));
        assert!(SHADER.contains("if (inv_r > 0.0 && dist_sq > 1e-8)"));
        assert!(SHADER.contains("if (spot_dir_len > 1e-6)"));
        assert!(!SHADER.contains("rim_out"), "host-invented rim_out must be removed from BasePass SHADER");
    }

    #[test]
    fn merge_frame_dynamic_lights_integrates_cleanly_with_pack_dynamic_lights() {
        // 160 static lights scattered across the level (> MAX_DYNAMIC_LIGHTS).
        let mut static_lights = Vec::with_capacity(160);
        for i in 0..160 {
            static_lights.push(DynamicLight::point(
                format!("Map.Lamp_{i:03}"),
                [(i as f32) * 150.0, 0.0, 120.0],
                [1.0, 0.85, 0.6],
                2.0,
                400.0,
            ));
        }
        let mut pool = TransientLightPool::new();
        pool.set_phaselock_orb_light(Some([100.0, 20.0, 80.0]));
        assert!(pool.spawn_muzzle_flash([5.0, 0.0, 60.0], [1.0, 0.75, 0.25], 160.0, 0.08));
        assert!(pool.spawn_elemental_burst([60.0, -20.0, 50.0], [0.2, 1.0, 0.3], 280.0, 3.5, 0.3));
        let transient = pool.active_lights();
        assert_eq!(transient.len(), 3);

        let merged = merge_frame_dynamic_lights(&static_lights, &transient, [0.0, 0.0, 60.0], MAX_DYNAMIC_LIGHTS);
        assert_eq!(merged.len(), MAX_DYNAMIC_LIGHTS);
        // Transient combat lights occupy the first 3 priority slots.
        assert!(merged[0].path.starts_with("Transient."));
        assert!(merged[1].path.starts_with("Transient."));
        assert!(merged[2].path.starts_with("Transient."));

        // Pack into GPU uniform buffer: every merged light (<= 128) is preserved and finite.
        let (bytes, active) = pack_dynamic_lights(&merged);
        assert_eq!(active, MAX_DYNAMIC_LIGHTS);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize, MAX_DYNAMIC_LIGHTS);
        let read_f32 = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let mut found_phaselock = false;
        let mut found_muzzle = false;
        for i in 0..active {
            let base = 16 + i * GPU_LIGHT_BYTES;
            let pos = [read_f32(base), read_f32(base + 4), read_f32(base + 8)];
            if pos == [100.0, 20.0, 80.0] {
                found_phaselock = true;
            }
            if pos == [5.0, 0.0, 60.0] {
                found_muzzle = true;
            }
            for f_idx in 0..16 {
                assert!(read_f32(base + f_idx * 4).is_finite());
            }
        }
        assert!(found_phaselock, "Phaselock orb light missing from packed GPU buffer");
        assert!(found_muzzle, "Muzzle flash light missing from packed GPU buffer");
    }
}

#[cfg(test)]
mod perf_gpu_tests {
    //! Lane PERF-GPU-RENDER synthetic unit tests for WGSL dynamic-light fast paths, frustum sphere
    //! culling, adaptive GPU light budgets, camera-hysteresis caching, and tiny-detail culling
    //! (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::draw::{Batch, Instance, MeshData, SectionRange, Vertex, instances_world_bounds};
    use crate::executor::block_on;
    use crate::frame::Placement;
    use crate::lighting::{
        INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS, filter_lights_in_frustum_planes,
    };
    use crate::material::{Blend, SkyInputs};
    use ow_core::units::Rotator;

    #[test]
    fn wgsl_dynamic_light_fast_path_checks_squared_distance_before_sqrt_and_gates_specular() {
        assert!(SHADER.contains("if (light_count > 0u)"));
        assert!(SHADER.contains("let norm_d_sq = dist_sq * (inv_r * inv_r);"));
        assert!(SHADER.contains("if (norm_d_sq < 1.0)"));
        assert!(SHADER.contains("if (atten > 0.02 && has_spec)"));
        let norm_d_sq_pos = SHADER
            .find("if (norm_d_sq < 1.0)")
            .expect("norm_d_sq check in SHADER");
        let sqrt_pos = SHADER
            .find("let dist = sqrt(dist_sq);")
            .expect("sqrt(dist_sq) in SHADER");
        assert!(
            norm_d_sq_pos < sqrt_pos,
            "squared-distance early-out must execute before sqrt(dist_sq)"
        );
    }

    #[test]
    fn frustum_intersects_sphere_handles_inside_straddling_behind_and_non_finite() {
        let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
        let vp = camera.view_projection(1280, 720).unwrap();
        let frustum = Frustum::from_view_proj(&vp);

        // Clearly in front of camera.
        assert!(frustum.intersects_sphere([300.0, 0.0, 0.0], 50.0));
        // Behind camera, strictly outside near plane (near = 10 uu).
        assert!(!frustum.intersects_sphere([-400.0, 0.0, 0.0], 100.0));
        // Behind camera origin, but radius reaches across near plane into view.
        assert!(frustum.intersects_sphere([-20.0, 0.0, 0.0], 50.0));
        // Strictly outside horizontal frustum side plane.
        assert!(!frustum.intersects_sphere([100.0, 900.0, 0.0], 50.0));
        // Large radius straddling side plane back into the frustum.
        assert!(frustum.intersects_sphere([100.0, 200.0, 0.0], 250.0));

        // Non-finite inputs and negative radii are treated conservatively as visible.
        assert!(frustum.intersects_sphere([f32::NAN, 0.0, 0.0], 50.0));
        assert!(frustum.intersects_sphere([0.0, f32::INFINITY, 0.0], 50.0));
        assert!(frustum.intersects_sphere([-400.0, 0.0, 0.0], f32::NAN));
        assert!(frustum.intersects_sphere([-400.0, 0.0, 0.0], -10.0));

        // Invalid frustum (non-finite matrix) disables culling conservatively.
        let bad_vp = Mat4 {
            cols: [[f32::NAN; 4]; 4],
        };
        let bad_frustum = Frustum::from_view_proj(&bad_vp);
        assert!(bad_frustum.intersects_sphere([-400.0, 0.0, 0.0], 10.0));

        // planes_f32 agrees with filter_lights_in_frustum_planes on the same camera.
        let planes = frustum.planes_f32();
        let lights = vec![
            DynamicLight::point("Visible", [300.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
            DynamicLight::point("Behind", [-400.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
            DynamicLight::point("Far", [6_000.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
        ];
        let kept = filter_lights_in_frustum_planes(&lights, &planes, 4_500.0, [0.0; 3]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].path, "Visible");
    }

    #[test]
    fn tiny_detail_culling_keeps_near_and_large_and_culls_far_tiny_meshes() {
        let eye = [0.0, 0.0, 0.0];
        let min_d = DEFAULT_DETAIL_CULL_MIN_DIST_UU;
        let dgpu_tan = DEFAULT_DETAIL_CULL_TAN_THRESHOLD;
        let igpu_tan = INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD;

        // Close tiny mesh (15 uu at 500 uu) is inside min_cull_dist -> NEVER culled.
        assert!(!should_cull_tiny_detail_sphere([500.0, 0.0, 0.0], 15.0, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([500.0, 0.0, 0.0], 15.0, eye, min_d, igpu_tan));

        // Huge distant building (radius 600 uu at 20,000 uu -> angular 0.03 >> 0.006) -> NEVER culled.
        assert!(!should_cull_tiny_detail_sphere([20_000.0, 0.0, 0.0], 600.0, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([20_000.0, 0.0, 0.0], 600.0, eye, min_d, igpu_tan));

        // Tiny distant detail mesh (radius 15 uu at 5,000 uu -> 0.003 < 0.004) -> CULLED.
        assert!(should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, eye, min_d, dgpu_tan));
        assert!(should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, eye, min_d, igpu_tan));

        // Mid-small mesh (radius 25 uu at 5,000 uu -> 0.005): kept on discrete (0.004), culled on iGPU (0.006).
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 25.0, eye, min_d, dgpu_tan));
        assert!(should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 25.0, eye, min_d, igpu_tan));

        // Zero threshold disables detail culling; non-finite inputs conservatively keep visible.
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, eye, min_d, 0.0));
        assert!(!should_cull_tiny_detail_sphere([f32::NAN, 0.0, 0.0], 15.0, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], f32::NAN, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, [f32::INFINITY, 0.0, 0.0], min_d, dgpu_tan));

        // Bounding sphere helper: exact cube center/radius and invalid AABB rejection.
        let (c, r) = aabb_bounding_sphere([-10.0, 0.0, 10.0], [10.0, 20.0, 30.0]).expect("valid AABB");
        assert_eq!(c, [0.0, 10.0, 20.0]);
        assert!((f64::from(r) - sqrt_f64(300.0)).abs() < 1e-4, "radius={r}");
        assert!(aabb_bounding_sphere([10.0, 0.0, 0.0], [0.0, 10.0, 10.0]).is_none());
        assert!(aabb_bounding_sphere([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn pack_dynamic_lights_capped_respects_gpu_budget_and_keeps_full_default() {
        let mut lights = Vec::with_capacity(80);
        for i in 0..80 {
            lights.push(DynamicLight::point(
                format!("Lamp_{i:03}"),
                [(i as f32) * 1600.0, 0.0, 100.0],
                [1.0, 0.8, 0.6],
                2.0,
                300.0,
            ));
        }
        let (bytes_igpu, count_igpu) =
            pack_dynamic_lights_capped(&lights, INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(count_igpu, INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(
            u32::from_le_bytes(bytes_igpu[0..4].try_into().unwrap()) as usize,
            INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS
        );

        let (_, count_dgpu) = pack_dynamic_lights_capped(&lights, DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(count_dgpu, DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);

        let (_, count_full) = pack_dynamic_lights(&lights);
        assert_eq!(count_full, 80);

        let (bytes_zero, count_zero) = pack_dynamic_lights_capped(&lights, 0);
        assert_eq!(count_zero, 0);
        assert_eq!(u32::from_le_bytes(bytes_zero[0..4].try_into().unwrap()), 0);
    }

    #[test]
    fn camera_orientation_hysteresis_detects_32uu_move_and_3deg_rotation() {
        let cam0 = FlyCamera::at([0.0, 0.0, 100.0], Rotator::default());
        let vp0 = cam0.view_projection(1280, 720).unwrap();
        let snap0 = extract_camera_orientation(&vp0, cam0.position).expect("snap0");

        // Small move (10 uu <= 32 uu) -> no re-cull needed.
        let cam_small_move = FlyCamera::at([10.0, 0.0, 100.0], Rotator::default());
        let vp_sm = cam_small_move.view_projection(1280, 720).unwrap();
        let snap_sm = extract_camera_orientation(&vp_sm, cam_small_move.position).expect("snap_sm");
        assert!(!camera_moved_or_rotated(snap0, snap_sm));

        // Move > 32 uu (40 uu) -> re-cull triggered.
        let cam_big_move = FlyCamera::at([40.0, 0.0, 100.0], Rotator::default());
        let vp_bm = cam_big_move.view_projection(1280, 720).unwrap();
        let snap_bm = extract_camera_orientation(&vp_bm, cam_big_move.position).expect("snap_bm");
        assert!(camera_moved_or_rotated(snap0, snap_bm));

        // Small yaw (~1 deg = 182 rotator units <= 3 deg) -> no re-cull needed.
        let cam_small_rot = FlyCamera::at([0.0, 0.0, 100.0], Rotator::new(0, 182, 0));
        let vp_sr = cam_small_rot.view_projection(1280, 720).unwrap();
        let snap_sr = extract_camera_orientation(&vp_sr, cam_small_rot.position).expect("snap_sr");
        assert!(!camera_moved_or_rotated(snap0, snap_sr));

        // Larger yaw (~5 deg = 910 rotator units > 3 deg) -> re-cull triggered.
        let cam_big_rot = FlyCamera::at([0.0, 0.0, 100.0], Rotator::new(0, 910, 0));
        let vp_br = cam_big_rot.view_projection(1280, 720).unwrap();
        let snap_br = extract_camera_orientation(&vp_br, cam_big_rot.position).expect("snap_br");
        assert!(camera_moved_or_rotated(snap0, snap_br));
    }

    fn unit_tri_mesh(half: f32) -> MeshData {
        let vertices = [
            [0.0, -half, -half],
            [0.0, half, -half],
            [0.0, -half, half],
        ]
        .map(|position| Vertex {
            position,
            normal: [-1.0, 0.0, 0.0],
            uv: [0.0, 0.0],
            lightmap_uv: [0.0, 0.0],
        })
        .to_vec();
        MeshData {
            path: "Meshes.PerfProbe".into(),
            vertices,
            indices: vec![0, 1, 2],
            sections: vec![SectionRange {
                first_index: 0,
                index_count: 3,
            }],
            lightmap_uvs: false,
        }
    }

    #[test]
    fn gpu_shader_compiles_and_culls_far_tiny_detail_sky_immune_and_behind_lights() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // 4 batches:
        // 0: close tiny mesh (half=10, radius ~= 14.1 uu) at 400 uu -> KEPT
        // 1: far tiny mesh (half=10, radius ~= 14.1 uu) at 5000 uu -> DETAIL-CULLED
        // 2: huge far building (half=500, radius ~= 707 uu) at 10000 uu -> KEPT
        // 3: sky mesh (tiny local half=10, placed at 5000 uu) -> SKY NEVER CULLED
        let tiny_mesh = unit_tri_mesh(10.0);
        let huge_mesh = unit_tri_mesh(500.0);
        let make_batch = |mesh_idx: u32, mesh: &MeshData, x: f32, material: Option<u32>| {
            let affine = Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = if material.is_some() {
                None
            } else {
                instances_world_bounds(mesh.local_bounds(), &instances)
            };
            Batch {
                key: BatchKey {
                    mesh: mesh_idx,
                    section: 0,
                    material,
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances,
                bounds,
            }
        };
        let sky_slot = MaterialSlot {
            path: "Mats.SkyProbe".into(),
            diffuse: Vec::new(),
            constant: None,
            blend: Blend::Opaque,
            unlit: true,
            clip: crate::material::DEFAULT_CLIP,
            sky: Some(SkyInputs {
                strip: "Tex.Missing".into(),
                clouds: "Tex.Missing".into(),
                time_of_day: 0.0,
                sky_brightness: 1.0,
                cloud_brightness: 1.0,
                cloud_cap_opacity: 0.0,
            }),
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
        let plan = DrawPlan {
            meshes: vec![tiny_mesh.clone(), huge_mesh.clone()],
            slots: vec![sky_slot],
            lightings: Vec::new(),
            batches: vec![
                make_batch(0, &tiny_mesh, 400.0, None),
                make_batch(0, &tiny_mesh, 5_000.0, None),
                make_batch(1, &huge_mesh, 10_000.0, None),
                make_batch(0, &tiny_mesh, 5_000.0, Some(0)),
            ],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };
        let mut renderer = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut no_tex,
        )
        .expect("SceneRenderer compiles optimized WGSL cleanly");

        // GPU profile switching works cleanly.
        assert_eq!(renderer.max_dynamic_lights(), DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS);
        renderer.configure_for_device_type(wgpu::DeviceType::IntegratedGpu);
        assert_eq!(renderer.max_dynamic_lights(), INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS);
        assert_eq!(renderer.max_dynamic_lights(), 16);
        assert_eq!(renderer.detail_cull_tan_threshold(), INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD);
        assert_eq!(renderer.detail_cull_min_dist_uu(), INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU);
        assert!(!renderer.post_process().ssao_enabled());
        if crate::postprocess::env_render_scale_override().is_none() {
            assert_eq!(
                renderer.post_process().render_scale(),
                crate::postprocess::INTEGRATED_GPU_RENDER_SCALE
            );
        }
        renderer.configure_for_device_type(wgpu::DeviceType::DiscreteGpu);
        assert_eq!(renderer.max_dynamic_lights(), DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(renderer.max_dynamic_lights(), 64);
        assert_eq!(renderer.detail_cull_tan_threshold(), DEFAULT_DETAIL_CULL_TAN_THRESHOLD);
        assert_eq!(renderer.detail_cull_min_dist_uu(), DEFAULT_DETAIL_CULL_MIN_DIST_UU);
        assert!(renderer.post_process().ssao_enabled());
        if crate::postprocess::env_render_scale_override().is_none() {
            assert_eq!(
                renderer.post_process().render_scale(),
                crate::postprocess::DEFAULT_RENDER_SCALE
            );
        }

        // Push 3 lights: 1 in front, 1 behind camera, 1 far out of range.
        renderer.set_dynamic_lights(
            &queue,
            &[
                DynamicLight::point("InFront", [300.0, 0.0, 0.0], [1.0, 0.8, 0.6], 2.0, 200.0),
                DynamicLight::point("Behind", [-600.0, 0.0, 0.0], [1.0, 0.2, 0.2], 2.0, 100.0),
                DynamicLight::point("TooFar", [7_000.0, 0.0, 0.0], [0.2, 0.4, 1.0], 2.0, 200.0),
            ],
        );

        let camera = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let _ = renderer
            .capture(&device, &queue, (64, 64), &vp, camera.position)
            .expect("capture");

        // Close tiny + huge far + sky = 3 visible; far tiny = 1 culled.
        assert_eq!(renderer.last_visible_draws(), 3);
        assert_eq!(renderer.last_culled_draws(), 1);
        // Depth pre-pass runs only for the 2 visible opaque batches (never sky).
        assert_eq!(renderer.last_depth_prepass_draws(), 2);
        // Only the in-front light survives automatic frustum + distance culling!
        assert_eq!(renderer.dynamic_light_count(), 1);
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    fn constant_slot(name: &str, rgb: [f32; 3], blend: Blend) -> MaterialSlot {
        MaterialSlot {
            path: name.into(),
            diffuse: Vec::new(),
            constant: Some(rgb),
            blend,
            unlit: false,
            clip: crate::material::DEFAULT_CLIP,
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
        }
    }

    #[test]
    fn depth_prepass_renders_single_opaque_and_rejects_occluded_back_geometry_cleanly() {
        assert!(SHADER.contains("fn vs_depth_prepass("));
        assert!(SHADER.contains("@invariant @builtin(position)"));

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Build a large quad (2 triangles) centered at (0, 0, 0) in YZ plane facing -X.
        let quad = {
            let h = 120.0f32;
            let vertices = [
                [0.0, -h, -h],
                [0.0, h, -h],
                [0.0, h, h],
                [0.0, -h, h],
            ]
            .map(|position| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv: [0.0, 0.0],
                lightmap_uv: [0.0, 0.0],
            })
            .to_vec();
            MeshData {
                path: "Meshes.DepthPrepassQuad".into(),
                vertices,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: false,
            }
        };
        let place_batch = |x: f32, material: u32, two_sided: bool, scale_y: f32| {
            let affine = Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0, scale_y, 1.0])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = instances_world_bounds(quad.local_bounds(), &instances);
            Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(material),
                    lighting: None,
                    two_sided,
                    mirrored: affine.mirrors(),
                },
                instances,
                bounds,
            }
        };

        let camera = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };

        // 1. Single opaque red quad: depth pre-pass + Equal color pass must produce non-zero lit red pixels.
        let single_plan = DrawPlan {
            meshes: vec![quad.clone()],
            slots: vec![constant_slot("Mats.Red", [0.95, 0.08, 0.08], Blend::Opaque)],
            lightings: Vec::new(),
            batches: vec![place_batch(200.0, 0, true, 1.0)],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut single_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &single_plan,
            Lighting::viewer(),
            &mut no_tex,
        )
        .unwrap();
        single_r.set_ink_outlines(false);
        let single_rgba = single_r
            .capture(&device, &queue, (64, 64), &vp, camera.position)
            .unwrap();
        let center_px = |rgba: &[u8], w: usize, h: usize| -> [u8; 4] {
            let off = ((h / 2) * w + (w / 2)) * 4;
            [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
        };
        let single_c = center_px(&single_rgba, 64, 64);
        assert!(
            single_c[0] > 100 && single_c[0] > single_c[1] + 50 && single_c[0] > single_c[2] + 50,
            "single opaque red quad must render lit red under depth pre-pass Equal compare, got {single_c:?}"
        );
        assert_eq!(single_r.last_depth_prepass_draws(), 1);

        // 2. Overlapping occluders in worst-case draw order (far green batch 0 drawn before near red
        //    batch 1, plus mirrored front batch variant): depth pre-pass + Equal compare must
        //    reject 100% of occluded back green pixels and output crisp front red!
        let overlap_plan = DrawPlan {
            meshes: vec![quad.clone()],
            slots: vec![
                constant_slot("Mats.BackGreen", [0.05, 0.95, 0.05], Blend::Opaque),
                constant_slot("Mats.FrontRed", [0.95, 0.05, 0.05], Blend::Opaque),
            ],
            lightings: Vec::new(),
            batches: vec![
                place_batch(320.0, 0, true, 1.0),
                place_batch(180.0, 1, false, -1.0),
            ],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut overlap_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &overlap_plan,
            Lighting::viewer(),
            &mut no_tex,
        )
        .unwrap();
        overlap_r.set_ink_outlines(false);
        let overlap_rgba = overlap_r
            .capture(&device, &queue, (64, 64), &vp, camera.position)
            .unwrap();
        let overlap_c = center_px(&overlap_rgba, 64, 64);
        assert!(
            overlap_c[0] > 100 && overlap_c[0] > overlap_c[1] + 60,
            "front red occluder must win cleanly over occluded back green quad, got {overlap_c:?}"
        );
        assert_eq!(overlap_r.last_depth_prepass_draws(), 2);

        // 3. Same overlapping scene under IntegratedGpu profile (0.75x render scale + SSAO off)
        //    must upscale cleanly to 128x72 with valid non-zero lit front-red pixels and 0 errors.
        overlap_r.set_integrated_gpu_profile(true);
        overlap_r.post_process_mut().set_render_scale(0.75);
        assert_eq!(overlap_r.max_dynamic_lights(), 16);
        assert_eq!(overlap_r.detail_cull_tan_threshold(), 0.008);
        assert_eq!(overlap_r.detail_cull_min_dist_uu(), 700.0);
        assert!(!overlap_r.post_process().ssao_enabled());
        assert_eq!(overlap_r.post_process().render_scale(), 0.75);

        let vp_16_9 = camera.view_projection(128, 72).unwrap();
        let scaled_rgba = overlap_r
            .capture(&device, &queue, (128, 72), &vp_16_9, camera.position)
            .unwrap();
        assert_eq!(overlap_r.post_process().scene_size(), Some((96, 54)));
        let scaled_c = center_px(&scaled_rgba, 128, 72);
        assert!(
            scaled_c[0] > 100 && scaled_c[0] > scaled_c[1] + 60,
            "0.75x scaled capture must preserve front red occluder cleanly, got {scaled_c:?}"
        );

        // Restore discrete GPU profile cleanly.
        overlap_r.set_integrated_gpu_profile(false);
        assert_eq!(overlap_r.max_dynamic_lights(), 64);
        assert_eq!(overlap_r.detail_cull_tan_threshold(), 0.004);
        assert_eq!(overlap_r.detail_cull_min_dist_uu(), 900.0);
        assert!(overlap_r.post_process().ssao_enabled());
        if crate::postprocess::env_render_scale_override().is_none() {
            assert_eq!(overlap_r.post_process().render_scale(), 1.0);
        }

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn true_slab_dual_layer_fog_sky_horizon_blend_and_cool_snow_ground_gi() {
        use crate::lighting::{HeightFog, SceneLights, SkyLight, Sun, linear_color};
        use ow_core::units::Rotator;

        // 1. True UE3 slab height fog: uniform density below fog_height (does NOT explode exponentially
        //    deep below fog_height), smoothly tapering above fog_height over ~900 uu, clamped at extinction.
        let mut slab = FogParams::height_fog([0.2, 0.4, 0.9], 0.0, 0.000_15, 2_000.0, 0.001, 0.85, 0.4);
        slab.is_slab = true;
        slab.extinction_distance = 12_000.0;

        let at_ceiling = slab.eval_height_fog_factor(1_800.0, 1_800.0, 3_000.0);
        let deep_below = slab.eval_height_fog_factor(-4_000.0, -4_000.0, 3_000.0);
        assert!(
            (at_ceiling - deep_below).abs() < 1e-5,
            "true slab fog must stay uniform below fog_height: ceiling={at_ceiling}, deep={deep_below}"
        );
        let above_ceiling = slab.eval_height_fog_factor(3_800.0, 3_800.0, 3_000.0);
        assert!(
            above_ceiling < at_ceiling * 0.25,
            "slab fog must taper smoothly above fog_height: above={above_ceiling}, below={at_ceiling}"
        );
        // Extinction distance clamp: distance beyond extinction_distance produces the same factor.
        let at_ext = slab.eval_height_fog_factor(1_500.0, 1_500.0, 12_000.0);
        let past_ext = slab.eval_height_fog_factor(1_500.0, 1_500.0, 50_000.0);
        assert!((at_ext - past_ext).abs() < 1e-5, "ext={at_ext}, past={past_ext}");

        // 2. Sky-dome horizon fog: disabled fog returns exact 0.0; active dual-layer snow fog blends
        //    strongly at horizon (ray_dir_z == 0.0) and clears cleanly toward zenith (ray_dir_z == 0.85).
        assert_eq!(FogParams::disabled().eval_sky_horizon_fog_factor(1_000.0, 0.0), 0.0);
        assert_eq!(FogParams::disabled().eval_sky_horizon_fog_factor(1_000.0, 0.5), 0.0);

        let mut lights = SceneLights::default();
        lights.sun = Some(Sun {
            path: "Sun_0".into(),
            level: "SynthSnow_Light".into(),
            rotation: Rotator::new(-8_192, 0, 0),
            color: [1.0, 0.98, 0.95],
            brightness: 3.5,
            tags_at: 0,
            light_guid: None,
        });
        lights.sky = Some(SkyLight {
            path: "SkyLight_0".into(),
            level: "SynthSnow_Light".into(),
            color: [0.35, 0.55, 0.90],
            brightness: 0.9,
            lower_color: [0.18, 0.34, 0.65],
            lower_brightness: 0.10,
        });
        let primary_fog = HeightFog {
            path: "HeightFog_0".into(),
            level: "SynthSnow_P".into(),
            height: 2_500.0,
            color: linear_color([85, 145, 251]),
            brightness: 1.0,
            density: 0.000_3,
            start_distance: 0.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: true,
        };
        let secondary_fog = HeightFog {
            path: "HeightFog_1".into(),
            level: "SynthSnow_Light".into(),
            height: 3_800.0,
            color: linear_color([166, 200, 251]),
            brightness: 2.0,
            density: 2e-5,
            start_distance: 4_000.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: false,
        };
        lights.height_fog = Some(primary_fog.clone());
        lights.height_fogs = vec![primary_fog, secondary_fog];

        let lighting = Lighting::from_scene(&lights);
        assert!(lighting.fog.is_slab);
        assert!(lighting.fog.secondary.is_some());
        let l2 = lighting.fog.secondary.unwrap();
        assert!(l2.is_slab);
        assert_eq!(l2.start, 4_000.0);

        // Foreground builds visible arctic blizzard mist (~0.20 at 800 uu), midground rich veil,
        // and distant horizon melts into fog (`UNVERIFIED` host calibration).
        let f_near = lighting.fog.eval_height_fog_factor(1_800.0, 1_800.0, 800.0);
        let f_mid = lighting.fog.eval_height_fog_factor(1_800.0, 1_800.0, 3_500.0);
        let f_far = lighting.fog.eval_height_fog_factor(1_800.0, 1_800.0, 14_000.0);
        assert!(f_near > 0.14 && f_near < 0.26, "near={f_near:?}");
        assert!(f_mid > f_near && f_mid > 0.50 && f_mid < 0.72, "mid={f_mid:?}");
        assert!(f_far > 0.80, "far={f_far:?}");

        let sky_horiz = lighting.fog.eval_sky_horizon_fog_factor(1_800.0, 0.0);
        let sky_zenith = lighting.fog.eval_sky_horizon_fog_factor(1_800.0, 0.85);
        assert!(sky_horiz > 0.85, "sky horizon must blend strongly into fog: {sky_horiz}");
        assert!(
            sky_zenith < sky_horiz * 0.45,
            "zenith sky must clear above fog slab: zenith={sky_zenith}, horiz={sky_horiz}"
        );

        // Cool snow ground bounce: sky_lower must remain cool arctic blue (B > R), never warm brown!
        assert!(
            lighting.sky_lower[2] > lighting.sky_lower[0] * 1.15,
            "snow ground GI must stay cool blue, got {:?}",
            lighting.sky_lower
        );

        // Dual-layer fog propagates into Globals, Terrain, and BSP uniforms cleanly.
        let gb = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &lighting);
        assert_eq!(gb.len(), GLOBALS_BYTES as usize);
        let tu = lighting.to_terrain_uniform();
        assert!(tu.fog_is_slab && tu.fog_secondary.is_some());
        let bu = lighting.to_bsp_uniform();
        assert!(bu.fog.is_slab && bu.fog.secondary.is_some());
    }

    #[test]
    fn daynight_lightmap_tint_floors_warm_shader_fog_bypass_and_sky_time_of_day() {
        let read_f32 = |bytes: &[u8], idx: usize| {
            f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
        };

        // 1. compute_daynight_lightmap_tint keeps R >= 0.38 and G >= 0.66 in deep arctic twilight,
        //    while neutral daytime light stays [1.0, 1.0, 1.0] (tw == 0.0).
        let (neutral_tint, neutral_tw) = compute_daynight_lightmap_tint([1.0, 1.0, 1.0], [0.5, 0.5, 0.5]);
        assert!((neutral_tint[0] - 1.0).abs() < 1e-6 && (neutral_tint[1] - 1.0).abs() < 1e-6 && (neutral_tint[2] - 1.0).abs() < 1e-6);
        assert_eq!(neutral_tw, 0.0);

        let (tw_tint, tw) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        assert!(tw_tint[0] >= 0.38 - 1e-6, "R floor must stay >= 0.38: {tw_tint:?}");
        assert!(tw_tint[1] >= 0.66 - 1e-6, "G floor must stay >= 0.66: {tw_tint:?}");
        assert!(tw > 0.7, "expected strong twilight weight: {tw}");

        let (floor_tint, floor_tw) = compute_daynight_lightmap_tint([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        assert!((floor_tint[0] - 0.38).abs() < 1e-6, "pure-blue twilight R floor must clamp to 0.38: {floor_tint:?}");
        assert!((floor_tint[1] - 0.66).abs() < 1e-6, "pure-blue twilight G floor must clamp to 0.66: {floor_tint:?}");
        assert!(floor_tw > 0.8, "expected strong twilight weight: {floor_tw}");

        // 2. Negative packed specular_power signals allow_fog == false -> material.sky.w == 1.0
        //    while keeping specular_power magnitude positive and alpha/blend untouched.
        let mut aurora = constant_slot("Aurora", [0.2, 0.5, 0.6], Blend::Additive);
        aurora.specular_power = -DEFAULT_SPECULAR_POWER;
        let ab = material_bytes(Some(&aurora), Pass::Additive, 0.0, [0.0; 3], false);
        assert_eq!(read_f32(&ab, 7), 2.0, "additive alpha mode must stay 2.0");
        assert_eq!(read_f32(&ab, 11), 1.0, "allow_fog == false must pack 1.0 into material.sky.w");
        assert_eq!(read_f32(&ab, 23), DEFAULT_SPECULAR_POWER, "specular_power magnitude must unpack positive");

        let normal_add = constant_slot("NormalAdd", [0.2, 0.5, 0.6], Blend::Additive);
        let nb = material_bytes(Some(&normal_add), Pass::Additive, 0.0, [0.0; 3], false);
        assert_eq!(read_f32(&nb, 11), 0.0, "allow_fog == true must pack 0.0 into material.sky.w");

        // 3. sky_time_of_day drives material.sky.x when Some(t) and falls back to SkyInputs::column() when None.
        let mut sky_slot = constant_slot("Sky", [1.0, 1.0, 1.0], Blend::Opaque);
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.Strip".into(),
            clouds: "Tex.Clouds".into(),
            time_of_day: 64.0,
            sky_brightness: 1.0,
            cloud_brightness: 1.0,
            cloud_cap_opacity: 1.0,
        });
        let sb_default = material_bytes_with_sky_time_of_day(Some(&sky_slot), Pass::Sky, 0.0, [0.0; 3], false, None);
        assert!((read_f32(&sb_default, 8) - 0.25).abs() < 1e-6);
        let sb_override = material_bytes_with_sky_time_of_day(Some(&sky_slot), Pass::Sky, 0.0, [0.0; 3], false, Some(192.0));
        assert!((read_f32(&sb_override, 8) - 0.75).abs() < 1e-6);

        // 4. globals_bytes packs sky_time_of_day into fog2_extra.zw (words 58..60).
        let lit_tod = Lighting::viewer().with_sky_time_of_day(Some(128.0));
        let gb_tod = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &lit_tod);
        assert!((read_f32(&gb_tod, 58) - 0.5).abs() < 1e-6);
        assert_eq!(read_f32(&gb_tod, 59), 1.0);
        let gb_none = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &Lighting::viewer());
        assert_eq!(read_f32(&gb_none, 58), 0.0);
        assert_eq!(read_f32(&gb_none, 59), 0.0);

        // 5. SHADER applies exact BL2 2-texture ToD lightmap (`D_tod` on E1 diffuse, `S_tod` on E1 specular,
        //    never on E0), removes obsolete lm_warmth / c1_crush_w heuristics, keeps fog bypass, and
        //    selects dynamic sky_col cleanly.
        assert!(SHADER.contains("l_diff_lm = (e0 + e1 * globals.lightmap_tint.rgb) * lm_normal_weight;"));
        assert!(SHADER.contains("l_spec_lm = (e0 + e1 * globals.tod_spec_sdf.rgb) * spec_view_weight * spec_albedo;"));
        assert!(SHADER.contains("indirect = l_diff_lm + sky_hemi_lm;"));
        assert!(!SHADER.contains("lm_warmth"), "obsolete lm_warmth heuristic must be removed");
        assert!(!SHADER.contains("c1_crush_w"), "obsolete c1_crush_w heuristic must be removed");
        assert!(SHADER.contains("let allow_fog = material.sky.w < 0.5;"));
        assert!(SHADER.contains("let sky_col = select(material.sky.x, globals.fog2_extra.z, globals.fog2_extra.w > 0.5);"));
        assert!(SHADER.contains("let u_tod = fract(sky_col);"));
    }

    #[test]
    fn baked_static_light_dedup_diffuse_shoulder_and_twilight_slate_guard() {
        let read_f32 = |bytes: &[u8], off: usize| {
            f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
        };
        let to_srgb_255 = |lin: [f32; 3]| -> [f32; 3] {
            [
                ow_core::num::pow_f32(lin[0].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[1].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[2].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
            ]
        };
        let srgb_hue_deg = |rgb: [f32; 3]| -> f32 {
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            let delta = max_c - min_c;
            if delta <= 1e-4 {
                return 0.0;
            }
            let h = if (max_c - rgb[0]).abs() < 1e-4 {
                60.0 * (((rgb[1] - rgb[2]) / delta).rem_euclid(6.0))
            } else if (max_c - rgb[1]).abs() < 1e-4 {
                60.0 * (((rgb[2] - rgb[0]) / delta) + 2.0)
            } else {
                60.0 * (((rgb[0] - rgb[1]) / delta) + 4.0)
            };
            h.rem_euclid(360.0)
        };

        // 1. Baked static lights pack cone_params.z == 1.0 while runtime movable/transient lights pack 0.0,
        //    and WGSL skips baked static lights on lightmapped surfaces (has_lm) while keeping them on !has_lm.
        let lights = vec![
            DynamicLight::point("StaticCol.FireBarrel", [0.0, 0.0, 80.0], [1.0, 0.35, 0.08], 8.0, 300.0)
                .with_static_baked(true),
            DynamicLight::point("Transient.MuzzleFlash", [20.0, 0.0, 80.0], [1.0, 0.8, 0.4], 4.0, 200.0),
        ];
        let (packed, active) = pack_dynamic_lights(&lights);
        assert_eq!(active, 2);
        // Slot 0 is highest score (8 * 300 = 2400 -> baked static), slot 1 is runtime dynamic (4 * 200 = 800).
        assert_eq!(read_f32(&packed, 16 + 56), 1.0, "baked static light must pack cone_params.z == 1.0");
        assert_eq!(
            read_f32(&packed, 16 + GPU_LIGHT_BYTES + 56),
            0.0,
            "runtime dynamic light must pack cone_params.z == 0.0"
        );
        assert!(SHADER.contains("let is_static_baked = dl.cone_params.z > 0.5;"));
        assert!(SHADER.contains("if (has_lm && is_static_baked) {"));
        assert!(SHADER.contains("let static_exposed = static_sum * (globals.params.x * 0.25);"));

        // 2. Chroma-preserving diffuse highlight shoulder leaves outdoor twilight snow bit-for-bit untouched
        //    while compressing hot fire-barrel white ice slabs to warm amber (R > G > B) with Y <= 200
        //    (allowing for the W6-7 C1 filmic highlight lift while blocking pink-white blowout ~245).
        let outdoor_snow_lin = [0.11, 0.19, 0.34];
        assert_eq!(eval_diffuse_highlight_shoulder(outdoor_snow_lin), outdoor_snow_lin);

        let pp_cfg = crate::postprocess::PostProcessConfig::default();
        let hot_ice_slab_lin = [1.35, 0.78, 0.24];
        let shouldered_slab = eval_diffuse_highlight_shoulder(hot_ice_slab_lin);
        assert!(
            shouldered_slab[0] > shouldered_slab[1] && shouldered_slab[1] > shouldered_slab[2],
            "shoulder must preserve warm amber R > G > B ratio: {shouldered_slab:?}"
        );
        let tonemapped = crate::postprocess::eval_tonemap_and_grade_rgb(shouldered_slab, &pp_cfg);
        let slab_srgb = to_srgb_255(tonemapped);
        let slab_y = 0.299 * slab_srgb[0] + 0.587 * slab_srgb[1] + 0.114 * slab_srgb[2];
        assert!(
            slab_y <= 200.0,
            "fire-barrel ice slab must stay Y <= 200 instead of pink-white blowout, got Y={slab_y:?} rgb={slab_srgb:?}"
        );
        assert!(
            slab_srgb[0] > slab_srgb[1] && slab_srgb[1] > slab_srgb[2],
            "tonemapped slab must stay warm amber (not pink-white B > G), got {slab_srgb:?}"
        );

        // 3. Post-exposure twilight shaded-indoor slate guard pulls dim and mid-shaded interior metal walls
        //    to natural arctic slate-blue (H <= 222 deg, S <= 0.72 even AFTER Glacial_P's
        //    Scene_MidTones=[1.0, 1.0, 0.8] and exposure=0.3589) while leaving bright outdoor snow (~217 deg),
        //    warm interiors, and static daytime maps ([1,1,1]) completely untouched.
        let srgb_sat = |rgb: [f32; 3]| -> f32 {
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            if max_c <= 1e-4 { 0.0 } else { (max_c - min_c) / max_c }
        };
        let mut glacial_pp = crate::postprocess::PostProcessConfig::default();
        glacial_pp.settings.mid_tones = [1.0, 1.0, 0.8];
        let glacial_exp = 0.3589f32;
        let (tw_tint, _) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);

        // Daytime map (Sanctuary_P): identity regardless of exposure.
        let day_ind = [0.06, 0.08, 0.22];
        assert_eq!(
            apply_twilight_shadow_slate_guard(day_ind, [1.0, 1.0, 1.0], glacial_exp),
            day_ind
        );

        // Bright outdoor snow static mesh (exp_ind.b >= 0.24): untouched and stays ~217 deg.
        let bright_snow_ind = [0.85 * tw_tint[0], 0.85 * tw_tint[1], 0.85 * tw_tint[2]];
        assert_eq!(
            apply_twilight_shadow_slate_guard(bright_snow_ind, tw_tint, glacial_exp),
            bright_snow_ind
        );
        let outdoor_ind = [0.5 * tw_tint[0], 0.5 * tw_tint[1], 0.5 * tw_tint[2]];
        let outdoor_lit = [
            0.32 * (outdoor_ind[0] + 0.015),
            0.35 * (outdoor_ind[1] + 0.075),
            0.38 * (outdoor_ind[2] + 0.45),
        ];
        let outdoor_srgb = to_srgb_255(crate::postprocess::eval_tonemap_and_grade_rgb(outdoor_lit, &pp_cfg));
        let outdoor_h = srgb_hue_deg(outdoor_srgb);
        assert!(
            (213.0..=221.0).contains(&outdoor_h),
            "outdoor twilight snow hue must stay near 217 deg, got H={outdoor_h:?} rgb={outdoor_srgb:?}"
        );

        // Shaded indoor metal switch walls under Glacial_P exposure=0.3589 + Scene_MidTones=[1.0, 1.0, 0.8]:
        // both dim indigo-leaning and mid-neutral (0.5 * tw_tint) baked walls stay cleanly H <= 222 deg (<= 224 deg)
        // and S <= 0.72!
        for (label, lm) in [
            ("dim_indigo", [0.15f32, 0.15, 0.30]),
            ("mid_switch_wall", [0.50f32, 0.50, 0.50]),
            ("dark_sky_bounce", [0.05f32, 0.12, 0.45]),
        ] {
            let raw_wall_ind = [lm[0] * tw_tint[0], lm[1] * tw_tint[1], lm[2] * tw_tint[2]];
            let guarded_wall_ind =
                apply_twilight_shadow_slate_guard(raw_wall_ind, tw_tint, glacial_exp);
            let wall_lit = [
                0.22 * guarded_wall_ind[0] * glacial_exp,
                0.22 * guarded_wall_ind[1] * glacial_exp,
                0.22 * guarded_wall_ind[2] * glacial_exp,
            ];
            let wall_srgb =
                to_srgb_255(crate::postprocess::eval_tonemap_and_grade_rgb(wall_lit, &glacial_pp));
            let wall_h = srgb_hue_deg(wall_srgb);
            let wall_s = srgb_sat(wall_srgb);
            assert!(
                (205.0..=222.0).contains(&wall_h) && wall_h <= 224.0,
                "{label} shaded indoor switch wall must stay arctic slate-blue H <= 222 deg post-ACES+midtones, got H={wall_h:?} rgb={wall_srgb:?}"
            );
            assert!(
                wall_s <= 0.72,
                "{label} shaded indoor switch wall saturation must stay <= 0.72, got S={wall_s:?} rgb={wall_srgb:?}"
            );
        }

        // Warm indoor baked wall: untouched.
        let warm_ind = [0.80, 0.42, 0.14];
        assert_eq!(
            apply_twilight_shadow_slate_guard(warm_ind, tw_tint, glacial_exp),
            warm_ind
        );
        // Sun-occluded indoor metal switch wall (`sun_occluded == true`): neutral industrial slate-steel
        // (`R >= 0.66 * B`, lifting out of navy-violet while preserving cool steel readability).
        let dim_steel_ind = [0.08, 0.12, 0.30];
        let occ_steel =
            apply_twilight_shadow_slate_guard_with_occlusion(dim_steel_ind, tw_tint, glacial_exp, true);
        assert!(
            occ_steel[0] >= occ_steel[2] * 0.65 && occ_steel[1] > occ_steel[0] && occ_steel[2] > occ_steel[1],
            "sun_occluded indoor metal switch wall must lift to neutral slate-steel: {occ_steel:?}"
        );
        assert!(SHADER.contains("var rgb = min(diffuse_lit + spec_out + raw_emissive + lake_extra_emissive, vec3<f32>(4.0));"));
        assert!(!SHADER.contains("0.36 * luma"), "invented 0.36 luma soft-shoulder crush must be removed");
    }

    #[test]
    fn flightmap1d_gamma_decode_and_frozen_pond_frost_breakup_gpu() {
        use crate::draw::{DiffuseCandidate, InstanceLight, LightMode, LightingSlot};

        // 1. WGSL decodes FLightMap1D per-vertex samples via guarded pow(2.2), unpacks OverrideVertexColors
        //    from @location(15) Uint32x4 (.zyxw BGRA -> RGBA), applies exact BL2 D_tod/S_tod ToD lightmap,
        //    uses exact quadratic SkyLight, and implements compiled Mat_FrozenLake parallax + snow mask.
        assert!(SHADER.contains("let raw_s0 = unpack4x8unorm(v.samples.x).zyx;"));
        assert!(SHADER.contains("out.s0 = select(vec3<f32>(0.0), pow(max(raw_s0, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s0 > vec3<f32>(0.0));"));
        assert!(SHADER.contains("out.s1 = select(vec3<f32>(0.0), pow(max(raw_s1, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s1 > vec3<f32>(0.0));"));
        assert!(SHADER.contains("out.vcolor = unpack4x8unorm(v.samples.z).zyxw;"));
        assert!(SHADER.contains("out.vcolor_flag = f32(v.samples.w & 1u);"));
        assert!(SHADER.contains("let sun_occluded = in.l3.w > 2.5 && in.l3.w < 3.5;"));
        assert!(SHADER.contains("l_diff_lm = (e0 + e1 * globals.lightmap_tint.rgb) * lm_normal_weight;"));
        assert!(SHADER.contains("indirect = l_diff_lm + sky_hemi_lm;"));
        assert!(SHADER.contains("let crack_contrast = clamp((ice_deep_r - 0.082) * 5.2 + 0.082, 0.008, 0.36);"));
        assert!(SHADER.contains("textureSampleGrad(normal_map, colour_sampler, uv_main, dw1_main, dw2_main)"));
        assert!(SHADER.contains("frozen_lake_frost_detail(w_pos_xy)"));
        assert!(SHADER.contains("else if (sun_occluded) {\n            visible = 0.0;"));

        // 2. Mathematical parity check: fire-lit FLightMap1D ice slab (c0 only, c1 = 0) stays 100% warm
        //    automatically under cool twilight lightmap_tint without lm_warmth heuristics.
        let to_srgb_255 = |lin: [f32; 3]| -> [f32; 3] {
            [
                ow_core::num::pow_f32(lin[0].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[1].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[2].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
            ]
        };
        let srgb_hue_deg = |rgb: [f32; 3]| -> f32 {
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            let delta = max_c - min_c;
            if delta <= 1e-4 {
                return 0.0;
            }
            let h = if (max_c - rgb[0]).abs() < 1e-4 {
                60.0 * (((rgb[1] - rgb[2]) / delta).rem_euclid(6.0))
            } else if (max_c - rgb[1]).abs() < 1e-4 {
                60.0 * (((rgb[2] - rgb[0]) / delta) + 2.0)
            } else {
                60.0 * (((rgb[0] - rgb[1]) / delta) + 4.0)
            };
            h.rem_euclid(360.0)
        };
        let (tw_tint, _) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        let mut glacial_pp = crate::postprocess::PostProcessConfig::default();
        glacial_pp.settings.mid_tones = [1.0, 1.0, 0.8];
        let eval_slab_vertex = |r: u8, g: u8, b: u8| -> ([f32; 3], f32, f32) {
            let s0 = decode_flightmap1d_fcolor_linear(r, g, b);
            let scale = 15.873f32;
            let c0_lin = [s0[0] * scale, s0[1] * scale, s0[2] * scale];
            let indirect = eval_directional_lightmap(c0_lin, [0.0; 3], tw_tint, 1.0);
            let ice_albedo = [0.16f32, 0.27, 0.37];
            let lit = eval_diffuse_highlight_shoulder([
                ice_albedo[0] * indirect[0] * 0.3589,
                ice_albedo[1] * indirect[1] * 0.3589,
                ice_albedo[2] * indirect[2] * 0.3589,
            ]);
            let srgb = to_srgb_255(crate::postprocess::eval_tonemap_and_grade_rgb(lit, &glacial_pp));
            let y = 0.299 * srgb[0] + 0.587 * srgb[1] + 0.114 * srgb[2];
            (srgb, srgb_hue_deg(srgb), y)
        };
        let (fire_rgb, fire_h, fire_y) = eval_slab_vertex(244, 123, 76);
        let (mid_rgb, mid_h, mid_y) = eval_slab_vertex(83, 56, 60);
        assert!(
            !(280.0..=360.0).contains(&fire_h) && fire_rgb[0] > fire_rgb[1] && fire_rgb[1] > fire_rgb[2],
            "fire-lit FLightMap1D vertex must be warm amber out of pink/magenta, got H={fire_h:?} rgb={fire_rgb:?}"
        );
        assert!(
            !(280.0..=360.0).contains(&mid_h),
            "mid-shaded FLightMap1D vertex must stay out of pink/magenta, got H={mid_h:?} rgb={mid_rgb:?}"
        );
        let mean_y = 0.5 * (fire_y + mid_y);
        assert!(
            mean_y <= 165.0 && (fire_y - mid_y) > 80.0,
            "FLightMap1D slab must stay mean Y <= 165 with crisp shading contrast, got fire_y={fire_y:?} mid_y={mid_y:?}"
        );

        // 3. CPU unit assertions for L7-2 exact D3D9 BasePass formulas:
        //    (a) Quadratic SkyLight: horizon N.z = 0 gives exact 0.25 (not 0.50!).
        let sky_h = eval_quadratic_skylight(0.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((sky_h[0] - 0.25).abs() < 1e-6 && (sky_h[1] - 0.25).abs() < 1e-6 && sky_h[2] == 0.0);
        let sky_z = eval_quadratic_skylight(1.0, [1.0, 0.5, 0.2], [0.1, 0.2, 0.3]);
        assert!((sky_z[0] - 1.0).abs() < 1e-6 && (sky_z[1] - 0.5).abs() < 1e-6 && (sky_z[2] - 0.2).abs() < 1e-6);

        //    (b) c0 is NEVER tinted by lightmap_tint; c1 IS tinted by lightmap_tint.
        let cool_tint = [0.32, 0.50, 1.0];
        let c0_only = eval_directional_lightmap([0.8, 0.4, 0.1], [0.0; 3], cool_tint, 1.0);
        assert_eq!(c0_only, [0.8, 0.4, 0.1]);
        let c1_only = eval_directional_lightmap([0.0; 3], [0.5, 0.5, 0.5], cool_tint, 1.0);
        assert!((c1_only[0] - 0.16).abs() < 1e-6 && (c1_only[1] - 0.25).abs() < 1e-6 && (c1_only[2] - 0.5).abs() < 1e-6);

        //    (c) pack_vertex_light_stream packs 16 bytes per vertex [s0, s1, override_bgra, has_vcolor].
        let packed_ov = pack_vertex_light_stream(None, Some(&[[10, 20, 30, 255]])).expect("override stream");
        assert_eq!(packed_ov.len(), 16);
        assert_eq!(&packed_ov[0..8], &[0u8; 8]);
        assert_eq!(&packed_ov[8..12], &[10, 20, 30, 255]);
        assert_eq!(u32::from_le_bytes(packed_ov[12..16].try_into().unwrap()), 1u32);
        let packed_s = pack_vertex_light_stream(Some(&[[1, 2, 3, 4, 5, 6, 7, 8]]), None).expect("sample stream");
        assert_eq!(&packed_s[0..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&packed_s[8..12], &[255, 255, 255, 255]);
        assert_eq!(u32::from_le_bytes(packed_s[12..16].try_into().unwrap()), 0u32);

        // 4. Headless GPU verification:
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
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
            payload.extend(words(&[1, 0, 64, 64, 0]));
            for _ in 0..16 {
                payload.extend(bgra);
            }
            payload.extend(words(&[4, 4]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &package,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .map_err(|e| e.to_string())
        };

        let lm_quad = {
            let h = 120.0f32;
            let vertices = [[0.0, -h, -h], [0.0, h, -h], [0.0, h, h], [0.0, -h, h]]
                .map(|position| Vertex {
                    position,
                    normal: [-1.0, 0.0, 0.0],
                    uv: [0.5, 0.5],
                    lightmap_uv: [0.5, 0.5],
                })
                .to_vec();
            MeshData {
                path: "Synth.LmQuad".into(),
                vertices,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let mut dark = Lighting {
            sun_direction: [-1.0, 0.0, 0.0],
            sun: [0.0; 3],
            sky_upper: [0.0; 3],
            sky_lower: [0.0; 3],
            exposure: 1.0,
            fog: FogParams::disabled(),
        };

        // (a) Both LightMode::Vertex AND LightMode::Texture decode R=128 via sRGB (~128..129 sRGB),
        //     and cool lightmap_tint tints ONLY c1, NEVER c0!
        let render_lm_case = |mode: LightMode, use_c1: bool, tint: Option<[f32; 3]>| -> [u8; 4] {
            let mut lgt = dark;
            lgt.fog.lightmap_tint = tint;
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode,
                lightmap_rect: [1.0, 1.0, 0.0, 0.0],
                scales: if use_c1 {
                    [[0.0; 3], [1.0; 3]]
                } else {
                    [[1.0; 3], [0.0; 3]]
                },
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(lm_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: if matches!(mode, LightMode::Texture) {
                    if use_c1 {
                        [Some("Tex.Black".into()), Some("Tex.Neutral128".into())]
                    } else {
                        [Some("Tex.Red128".into()), Some("Tex.Black".into())]
                    }
                } else {
                    [None, None]
                },
                samples: if matches!(mode, LightMode::Vertex) {
                    if use_c1 {
                        Some(vec![[0, 0, 0, 0, 128, 128, 128, 0]; 4])
                    } else {
                        Some(vec![[0, 0, 128, 0, 0, 0, 0, 0]; 4])
                    }
                } else {
                    None
                },
                shadow: None,
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.White", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.White".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![lm_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |path: &str| -> Result<TextureAsset, String> {
                match path {
                    "Tex.White" => solid_tex([255, 255, 255, 255]),
                    "Tex.Red128" => solid_tex([0, 0, 128, 255]),
                    "Tex.Neutral128" => solid_tex([128, 128, 128, 255]),
                    "Tex.Black" => solid_tex([0, 0, 0, 255]),
                    other => Err(format!("unexpected {other}")),
                }
            };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("SceneRenderer compiles cleanly");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let vtx_c0 = render_lm_case(LightMode::Vertex, false, Some([0.32, 0.50, 1.0]));
        let tex_c0 = render_lm_case(LightMode::Texture, false, Some([0.32, 0.50, 1.0]));
        let tex_c1_tinted = render_lm_case(LightMode::Texture, true, Some([0.32, 0.50, 1.0]));
        // c0 is NOT tinted by lightmap_tint and BOTH Vertex & Texture lightmaps sRGB-decode R=128 to ~128..129!
        assert!(
            vtx_c0[0].abs_diff(129) <= 4 && vtx_c0[1] == 0 && vtx_c0[2] == 0,
            "FLightMap1D c0 R=128 must sRGB-decode to ~129 untouched by lightmap_tint, got {vtx_c0:?}"
        );
        assert!(
            tex_c0[0].abs_diff(128) <= 4 && tex_c0[1] == 0 && tex_c0[2] == 0,
            "FLightMap2D c0 R=128 must sRGB-decode to ~128 untouched by lightmap_tint, got {tex_c0:?}"
        );
        // c1 IS tinted by cool lightmap_tint ([0.32, 0.50, 1.0]) -> B (~128) >> G (~93) > R (~76)!
        assert!(
            tex_c1_tinted[2].abs_diff(128) <= 5
                && tex_c1_tinted[2] > tex_c1_tinted[1] + 20
                && tex_c1_tinted[1] > tex_c1_tinted[0] + 8,
            "FLightMap2D c1 must be tinted by lightmap_tint [0.32, 0.50, 1.0], got {tex_c1_tinted:?}"
        );

        // (b) Quadratic SkyLight on vertical quad (N.z = 0) gives 0.25 (sRGB ~137), NOT 0.50 (~188),
        //     and RimShader_Color adds zero fake rim contribution.
        {
            dark.sky_upper = [1.0, 0.0, 0.0];
            dark.sky_lower = [0.0, 0.0, 0.0];
            let sky_with_rim = dark.with_rim_color(Some([0.0, 1.0, 1.0]));
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = instances_world_bounds(lm_quad.local_bounds(), &instances);
            let mat = constant_slot("Synth.SkyProbe", [1.0, 1.0, 1.0], Blend::Opaque);
            let plan = DrawPlan {
                meshes: vec![lm_quad.clone()],
                slots: vec![mat],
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
            let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                sky_with_rim,
                &mut no_tex,
            )
            .unwrap();
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            // 0.25 linear -> sRGB 137 (whereas old linear mix 0.50 gave ~188); G/B stay 0 (no fake rim).
            assert!(
                px[0].abs_diff(137) <= 5 && px[1] <= 2 && px[2] <= 2,
                "Quadratic SkyLight at N.z=0 must give ~137 sRGB (0.25 linear) with zero fake rim, got {px:?}"
            );
        }

        // (c) Compiled Mat_FrozenLake with GPU OverrideVertexColors (@location(15) Uint32x4):
        //     80% grayscale deep-R / 20% top-RGB parallax turns cyan FrozenLake into silvery frost-ice
        //     and blends smoothly into shoreline snow via OverrideVertexColors (vc.r, vc.g, vc.b).
        let pond_quad = {
            let h = 420.0f32;
            let verts = [
                ([-h, -h, 0.0], [0.0, 0.0]),
                ([h, -h, 0.0], [1.0, 0.0]),
                ([h, h, 0.0], [1.0, 1.0]),
                ([-h, h, 0.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.FrozenPond".into(),
                vertices: verts,
                // UE3 front-facing winding against +Z normal (`FRONT_FACE = Ccw`).
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let render_frozen_lake = |override_colors: Vec<[u8; 4]>| -> Vec<u8> {
            let mut pond_mat = constant_slot(
                crate::material::MAT_FROZEN_LAKE_PATH,
                [1.0, 1.0, 1.0],
                Blend::Opaque,
            );
            pond_mat.constant = None;
            pond_mat.diffuse = vec![DiffuseCandidate {
                path: crate::material::MAT_FROZEN_LAKE_TEXTURE.into(),
                priority: 100,
                stub: false,
            }];
            pond_mat.diffuse_tint = [1.0, 1.0, 1.0];
            pond_mat.snow_overlay = [0.32, 0.35, 0.38, 0.65];
            let pond_affine = Placement::new([0.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let pond_instances = vec![Instance::new(&pond_affine)];
            let pond_bounds = instances_world_bounds(pond_quad.local_bounds(), &pond_instances);
            let ov_slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: None,
                override_colors: Some(override_colors),
                shadow_1d: None,
            };
            let pond_plan = DrawPlan {
                meshes: vec![pond_quad.clone()],
                slots: vec![pond_mat],
                lightings: vec![ov_slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: pond_instances,
                    bounds: pond_bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let pond_light = Lighting {
                sun_direction: [0.0, 0.0, 1.0],
                sun: [0.35, 0.35, 0.35],
                sky_upper: [0.22, 0.28, 0.42],
                sky_lower: [0.10, 0.14, 0.22],
                exposure: 0.85,
                fog: FogParams::disabled(),
            };
            // Saturated cyan FrozenLake texture (BGRA: B=240, G=180, R=120) -> 80% R grayscale + 20% RGB
            // desaturates into silvery frost-ice instead of royal blue!
            let mut lake_tex = |path: &str| -> Result<TextureAsset, String> {
                if path == crate::material::MAT_FROZEN_LAKE_TEXTURE {
                    solid_tex([240, 180, 120, 255])
                } else {
                    Err(format!("unexpected {path}"))
                }
            };
            let mut pond_renderer = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &pond_plan,
                pond_light,
                &mut lake_tex,
            )
            .expect("Mat_FrozenLake renderer compiles cleanly");
            pond_renderer.set_ink_outlines(false);
            let cam = FlyCamera::at([-260.0, 0.0, 190.0], Rotator { pitch: -9000, yaw: 0, roll: 0 });
            let vp = cam.view_projection(64, 64).unwrap();
            pond_renderer
                .capture(&device, &queue, (64, 64), &vp, cam.position)
                .expect("Mat_FrozenLake capture")
        };

        // Case 1a: Pure open ice without glow (BGRA: B=0, G=128, R=0, A=255).
        let ice_noglow_rgba = render_frozen_lake(vec![[0, 128, 0, 255]; 4]);
        let ice_noglow_px = &ice_noglow_rgba[(40 * 64 + 32) * 4..][..4];
        // Case 1b: Pure open ice with vc.b glow (BGRA: B=200, G=128, R=0, A=255).
        let ice_rgba = render_frozen_lake(vec![[200, 128, 0, 255]; 4]);
        let ice_px = &ice_rgba[(40 * 64 + 32) * 4..][..4];
        // Silvery frost-ice: R stays substantial (not crushed royal blue) while B > R from 20% top RGB + cool glow/sky.
        assert!(
            ice_px[0] >= 90 && ice_px[2] > ice_px[0] && (ice_px[2] - ice_px[0]) < 95,
            "Mat_FrozenLake open ice must render silvery frosty blue-grey (not saturated royal blue), got {ice_px:?}"
        );
        // vc.b drives p_GlowColor (0.0792, 0.1801, 0.2431) * vc.b * ice_mask cleanly!
        assert!(
            ice_px[2] > ice_noglow_px[2] + 20 && ice_px[1] > ice_noglow_px[1] + 15,
            "OverrideVertexColors B=200 must add subtle cyan ice glow over B=0: glow={ice_px:?} noglow={ice_noglow_px:?}"
        );

        // Case 2: Solid shoreline snow (BGRA: B=0, G=30, R=255 full snow, A=255).
        let snow_rgba = render_frozen_lake(vec![[0, 30, 255, 255]; 4]);
        let snow_px = &snow_rgba[(40 * 64 + 32) * 4..][..4];
        // Shoreline snow has snow_mask=1 (ice_mask=0, no ice glow) -> bright neutral snow with much smaller B-R spread than ice.
        assert!(
            snow_px[0] >= 100
                && snow_px[2] + 25 < ice_px[2]
                && snow_px[2].saturating_sub(snow_px[0]) + 20 < ice_px[2].saturating_sub(ice_px[0]),
            "OverrideVertexColors R=255 shoreline snow must blend to neutral snow over ice: snow={snow_px:?} ice_noglow={ice_noglow_px:?} ice_glow={ice_px:?}"
        );

        // Case 3: Gradient shoreline (R=0 on -Y edge, R=255 on +Y edge) produces smooth spatial snow-to-ice breakup.
        let grad_rgba = render_frozen_lake(vec![
            [180, 90, 0, 255],
            [180, 90, 0, 255],
            [0, 90, 255, 255],
            [0, 90, 255, 255],
        ]);
        let mut min_b = 255u8;
        let mut max_b = 0u8;
        for py in 24..56 {
            for px in 12..52 {
                let off = (py * 64 + px) * 4;
                let b = grad_rgba[off + 2];
                if b > 20 {
                    min_b = min_b.min(b);
                    max_b = max_b.max(b);
                }
            }
        }
        assert!(
            max_b.saturating_sub(min_b) >= 12,
            "Mat_FrozenLake shoreline OverrideVertexColors gradient must show spatial ice-to-snow variation, got blue range {min_b}..={max_b}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn override_vertex_colors_bgra_pack_unpack_roundtrip_and_frozen_lake_feathering() {
        // 1. Exact UE3 FColor [B, G, R, A] -> u32 little-endian -> WGSL `unpack4x8unorm(v.samples.z).zyxw`
        //    must recover exact (R, G, B, A) in [0, 1] with zero channel swap!
        let wgsl_unpack4x8unorm_zyxw = |word: u32| -> [f32; 4] {
            let x = (word & 0xff) as f32 / 255.0; // byte 0 = B
            let y = ((word >> 8) & 0xff) as f32 / 255.0; // byte 1 = G
            let z = ((word >> 16) & 0xff) as f32 / 255.0; // byte 2 = R
            let w = ((word >> 24) & 0xff) as f32 / 255.0; // byte 3 = A
            [z, y, x, w] // .zyxw = (R, G, B, A)
        };
        let cases: &[[u8; 4]] = &[
            [10, 49, 20, 255],
            [240, 128, 15, 200],
            [0, 0, 255, 255],
            [255, 0, 0, 128],
            [17, 193, 83, 42],
        ];
        let packed = pack_vertex_light_stream(None, Some(cases)).expect("packed stream");
        assert_eq!(packed.len(), cases.len() * (VERTEX_LIGHT_BYTES as usize));
        for (i, &[b, g, r, a]) in cases.iter().enumerate() {
            let off = i * (VERTEX_LIGHT_BYTES as usize);
            let z_word = u32::from_le_bytes(packed[off + 8..off + 12].try_into().unwrap());
            let w_flag = u32::from_le_bytes(packed[off + 12..off + 16].try_into().unwrap());
            assert_eq!(w_flag, 1, "has_vcolor flag must be 1");
            let rgba = wgsl_unpack4x8unorm_zyxw(z_word);
            let expected = [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ];
            for ch in 0..4 {
                assert!(
                    (rgba[ch] - expected[ch]).abs() < 1e-6,
                    "BGRA [{b},{g},{r},{a}] unpack ch {ch}: got {}, expected {}",
                    rgba[ch],
                    expected[ch]
                );
            }
        }

        // 2. Feathered Mat_FrozenLake shoreline height-lerp stays exact 0.0 at R=0, exact 1.0 at R=1,
        //    and transitions smoothly without a 1-pixel cliff even when G is tiny (0.0..0.19).
        let eval_lake_snow_mask = |vc_r: f32, vc_g: f32, noise: f32| -> f32 {
            let h = noise * 0.70 + 0.15;
            let half_w = (vc_g.max(0.22) * 0.65).clamp(0.16, 0.55);
            let center = -half_w + vc_r * (1.0 + 2.0 * half_w);
            let t = ((center - (h - half_w)) / (2.0 * half_w)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        for &g in &[0.0f32, 0.05, 49.0 / 255.0, 0.5, 1.0] {
            for &noise in &[0.0f32, 0.25, 0.5, 0.75, 1.0] {
                assert_eq!(eval_lake_snow_mask(0.0, g, noise), 0.0, "pure ice R=0 must stay 0");
                assert_eq!(eval_lake_snow_mask(1.0, g, noise), 1.0, "full shoreline R=1 must reach 1");
            }
            // Maximum step per 0.01 change in vc.r stays gentle (<= 0.07, vs old 0.20 cliff at G=0.05).
            let mut prev = eval_lake_snow_mask(0.0, g, 0.5);
            for step in 1..=100 {
                let cur = eval_lake_snow_mask(step as f32 / 100.0, g, 0.5);
                assert!(cur >= prev - 1e-6, "snow_mask must be monotonic in vc.r");
                assert!(
                    cur - prev <= 0.07,
                    "shoreline snow_mask must feather softly without hard cliff (g={g}, step={step}, delta={})",
                    cur - prev
                );
                prev = cur;
            }
        }
    }

    #[test]
    fn instance_bytes_packs_shadow_mode_occluded_without_shadow_texture() {
        use crate::draw::{InstanceLight, ShadowMode};
        use crate::frame::Placement;
        use ow_core::units::Rotator;

        let affine = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let read_l3_w = |mode: ShadowMode, has_tex: bool| -> f32 {
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                shadow: mode,
                ..Default::default()
            };
            let mut bytes = Vec::new();
            instance_bytes(&inst, false, has_tex, &mut bytes);
            assert_eq!(bytes.len(), INSTANCE_BYTES as usize);
            f32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap())
        };
        assert_eq!(read_l3_w(ShadowMode::None, false), 0.0);
        assert_eq!(read_l3_w(ShadowMode::Factor, false), 0.0);
        assert_eq!(read_l3_w(ShadowMode::Factor, true), 1.0);
        assert_eq!(read_l3_w(ShadowMode::DistanceField, false), 0.0);
        assert_eq!(read_l3_w(ShadowMode::DistanceField, true), 2.0);
        // ShadowMode::Occluded carries no shadow atlas texture and MUST still encode 3.0.
        assert_eq!(read_l3_w(ShadowMode::Occluded, false), 3.0);
        assert_eq!(read_l3_w(ShadowMode::Occluded, true), 3.0);
    }

    #[test]
    fn sun_occluded_blocks_moonlight_and_frozen_lake_world_tiling_variance_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, InstanceLight, LightMode,
            LightingSlot, MeshData, SectionRange, ShadowMode, Vertex, instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &package,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            build_rgba_tex(4, 4, &bgra.repeat(16))
        };

        // (a) Warm orange FLightMap1D indoor wall facing strong blue outdoor moonlight:
        //     ShadowMode::Occluded must set visible = 0.0 (blocking blue moonlight diffuse & specular)
        //     while ShadowMode::None lets blue moonlight leak in.
        let wall_quad = {
            let verts = [
                ([0.0, -100.0, -100.0], [0.0, 0.0]),
                ([0.0, 100.0, -100.0], [1.0, 0.0]),
                ([0.0, 100.0, 100.0], [1.0, 1.0]),
                ([0.0, -100.0, 100.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.IndoorWall".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let render_wall = |shadow_mode: ShadowMode, sun_rgb: [f32; 3]| -> [u8; 4] {
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: sun_rgb,
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 1.0,
                fog: FogParams::disabled(),
            };
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [[1.0; 3], [0.0; 3]],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            // Warm fire-barrel FLightMap1D c0 (BGRA: B=20, G=100, R=210, A=0).
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[20, 100, 210, 0, 0, 0, 0, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.WallWhite", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.WallWhite".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex([255, 255, 255, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("indoor wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let blue_moon = [0.05, 0.25, 1.20];
        let ref_no_sun = render_wall(ShadowMode::None, [0.0; 3]);
        let occluded_px = render_wall(ShadowMode::Occluded, blue_moon);
        let unoccluded_px = render_wall(ShadowMode::None, blue_moon);

        // ShadowMode::Occluded matches zero-sun warm orange firelight pixel-for-pixel!
        assert!(
            occluded_px[0].abs_diff(ref_no_sun[0]) <= 1
                && occluded_px[1].abs_diff(ref_no_sun[1]) <= 1
                && occluded_px[2].abs_diff(ref_no_sun[2]) <= 1,
            "ShadowMode::Occluded must block 100% of blue moonlight: occluded={occluded_px:?} ref={ref_no_sun:?}"
        );
        // Unoccluded wall receives heavy blue moonlight leak (B jumps by >100 over warm firelight).
        assert!(
            unoccluded_px[2] > occluded_px[2] + 100,
            "ShadowMode::None must keep visible=1.0 for outdoor sunlit/moonlit meshes: unoccluded={unoccluded_px:?} occluded={occluded_px:?}"
        );
        assert!(
            occluded_px[0] > occluded_px[1] + 50 && occluded_px[1] > occluded_px[2] + 50,
            "Occluded indoor wall must preserve warm orange FLightMap1D (R >> G > B), got {occluded_px:?}"
        );

        // (b) Large 8,000 x 6,000 uu world-space Mat_FrozenLake plate with UV0 spanning only [0..1]
        //     and OverrideVertexColors.R = 0 everywhere: world-space tiling must yield crisp visible
        //     frost/crack texture variance (stdY >= 6.0) across the frozen pond interior.
        let large_plate = {
            let verts = [
                ([-4000.0, -3000.0, 0.0], [0.0, 0.0]),
                ([4000.0, -3000.0, 0.0], [1.0, 0.0]),
                ([4000.0, 3000.0, 0.0], [1.0, 1.0]),
                ([-4000.0, 3000.0, 0.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.LargeIcePlate".into(),
                vertices: verts,
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        // Synthetic 32x32 cracked-frost ice tile (BGRA: dark deep-ice pockets + bright frost cracks).
        let cracked_ice_tex = || -> Result<TextureAsset, String> {
            let mut data = Vec::with_capacity(32 * 32 * 4);
            for y in 0..32u32 {
                for x in 0..32u32 {
                    let crack = x == y || (x + y) % 16 == 0 || x == 7 || y == 21;
                    let frost = ((x / 4 + y / 4) % 2) == 0;
                    let px = if crack {
                        [250u8, 240, 230, 255]
                    } else if frost {
                        [235, 195, 155, 255]
                    } else {
                        [180, 110, 55, 255]
                    };
                    data.extend_from_slice(&px);
                }
            }
            build_rgba_tex(32, 32, &data)
        };
        let mut lake_mat = constant_slot(
            crate::material::MAT_FROZEN_LAKE_PATH,
            [1.0, 1.0, 1.0],
            Blend::Opaque,
        );
        lake_mat.constant = None;
        lake_mat.diffuse = vec![DiffuseCandidate {
            path: crate::material::MAT_FROZEN_LAKE_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        lake_mat.diffuse_tint = [1.0, 1.0, 1.0];
        lake_mat.snow_overlay = [0.32, 0.35, 0.38, 0.65];
        let plate_affine = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let plate_instances = vec![Instance::new(&plate_affine)];
        let plate_bounds = instances_world_bounds(large_plate.local_bounds(), &plate_instances);
        let plate_plan = DrawPlan {
            meshes: vec![large_plate],
            slots: vec![lake_mat],
            lightings: vec![LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: None,
                override_colors: Some(vec![[80, 128, 0, 255]; 4]),
                shadow_1d: None,
            }],
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: Some(0),
                    two_sided: true,
                    mirrored: false,
                },
                instances: plate_instances,
                bounds: plate_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let lake_light = Lighting {
            sun_direction: [0.3, 0.2, 0.9],
            sun: [0.35, 0.40, 0.55],
            sky_upper: [0.22, 0.30, 0.48],
            sky_lower: [0.10, 0.14, 0.22],
            exposure: 0.95,
            fog: FogParams::disabled(),
        };
        let mut lake_src = |path: &str| -> Result<TextureAsset, String> {
            if path == crate::material::MAT_FROZEN_LAKE_TEXTURE {
                cracked_ice_tex()
            } else {
                Err(format!("unexpected {path}"))
            }
        };
        let mut lake_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plate_plan,
            lake_light,
            &mut lake_src,
        )
        .expect("large Mat_FrozenLake renderer");
        lake_r.set_ink_outlines(false);
        let cam = FlyCamera::at(
            [-450.0, 0.0, 180.0],
            Rotator {
                pitch: -6500,
                yaw: 0,
                roll: 0,
            },
        );
        let vp = cam.view_projection(96, 96).unwrap();
        let rgba = lake_r
            .capture(&device, &queue, (96, 96), &vp, cam.position)
            .expect("large Mat_FrozenLake capture");
        let mut lumas = Vec::new();
        for py in 32..84 {
            for px in 16..80 {
                let off = (py * 96 + px) * 4;
                let y = 0.299 * f64::from(rgba[off])
                    + 0.587 * f64::from(rgba[off + 1])
                    + 0.114 * f64::from(rgba[off + 2]);
                lumas.push(y);
            }
        }
        let mean_y = lumas.iter().sum::<f64>() / (lumas.len() as f64);
        let var_y = lumas
            .iter()
            .map(|&y| {
                let d = y - mean_y;
                d * d
            })
            .sum::<f64>()
            / (lumas.len() as f64);
        let std_y = sqrt_f64(var_y);
        assert!(
            std_y >= 6.0,
            "Large world-space Mat_FrozenLake plate must show visible frost/crack detail (stdY >= 6.0), got stdY={std_y:?} (meanY={mean_y:?})"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn frozen_lake_world_normal_contrast_and_sun_occluded_c1_gate_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, InstanceLight, LightMode,
            LightingSlot, MeshData, SectionRange, ShadowMode, Vertex, instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &package,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            build_rgba_tex(4, 4, &bgra.repeat(16))
        };

        // (a) Mat_FrozenLake with tight low-contrast 0.066..0.109 linear-R synthetic FrozenLake
        //     texture (sRGB R in 73..=93, median ~81) + world-tiled faceted synthetic Ice_Nrm:
        //     must achieve stdY >= 9.0, mean horizontal gradient dx >= 0.85, and measurably
        //     richer facet variance than a flat normal map.
        let large_plate = {
            let verts = [
                ([-4000.0, -3000.0, 0.0], [0.0, 0.0]),
                ([4000.0, -3000.0, 0.0], [1.0, 0.0]),
                ([4000.0, 3000.0, 0.0], [1.0, 1.0]),
                ([-4000.0, 3000.0, 0.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.LargeIcePlateLowContrast".into(),
                vertices: verts,
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        // Low-contrast 32x32 ice tile: R strictly in 73..=93 sRGB (~0.066..0.109 linear, median ~0.082).
        let low_contrast_ice_tex = || -> Result<TextureAsset, String> {
            let mut data = Vec::with_capacity(32 * 32 * 4);
            for y in 0..32u32 {
                for x in 0..32u32 {
                    let ridge = x == y || (x + y) % 16 == 0 || ((x / 4 + y / 4) % 2 == 0 && (x % 4 == 0 || y % 4 == 0));
                    let pocket = ((x / 4 + y / 4) % 2) == 1;
                    let r: u8 = if ridge {
                        93
                    } else if pocket {
                        73
                    } else {
                        81
                    };
                    let g = r.saturating_add(24);
                    let b = r.saturating_add(58);
                    data.extend_from_slice(&[b, g, r, 255]);
                }
            }
            build_rgba_tex(32, 32, &data)
        };
        // Synthetic faceted crystal normal map (BGRA -> RGBA: R=nx, G=ny, B=nz).
        let faceted_ice_nrm_tex = || -> Result<TextureAsset, String> {
            let mut data = Vec::with_capacity(32 * 32 * 4);
            for y in 0..32u32 {
                for x in 0..32u32 {
                    let cell = (x / 4) * 7 + (y / 4) * 13;
                    let nx: u8 = match cell % 4 {
                        0 => 64,
                        1 => 192,
                        2 => 88,
                        _ => 168,
                    };
                    let ny: u8 = match (cell / 2) % 4 {
                        0 => 188,
                        1 => 72,
                        2 => 164,
                        _ => 92,
                    };
                    let nz: u8 = 232;
                    data.extend_from_slice(&[nz, ny, nx, 255]);
                }
            }
            build_rgba_tex(32, 32, &data)
        };
        let render_low_contrast_lake = |use_faceted_nrm: bool| -> Vec<u8> {
            let mut lake_mat = constant_slot(
                crate::material::MAT_FROZEN_LAKE_PATH,
                [1.0, 1.0, 1.0],
                Blend::Opaque,
            );
            lake_mat.constant = None;
            lake_mat.diffuse = vec![DiffuseCandidate {
                path: crate::material::MAT_FROZEN_LAKE_TEXTURE.into(),
                priority: 100,
                stub: false,
            }];
            lake_mat.normal_candidates = vec![DiffuseCandidate {
                path: "Synth.Ice_Nrm".into(),
                priority: 100,
                stub: false,
            }];
            lake_mat.diffuse_tint = [1.0, 1.0, 1.0];
            lake_mat.snow_overlay = [0.32, 0.35, 0.38, 0.65];
            let plate_affine = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let plate_instances = vec![Instance::new(&plate_affine)];
            let plate_bounds = instances_world_bounds(large_plate.local_bounds(), &plate_instances);
            let plate_plan = DrawPlan {
                meshes: vec![large_plate.clone()],
                slots: vec![lake_mat],
                lightings: vec![LightingSlot {
                    textures: [None, None],
                    shadow: None,
                    samples: None,
                    override_colors: Some(vec![[40, 128, 0, 255]; 4]),
                    shadow_1d: None,
                }],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: plate_instances,
                    bounds: plate_bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let lake_light = Lighting {
                sun_direction: [0.55, 0.25, 0.80],
                sun: [0.40, 0.48, 0.68],
                sky_upper: [0.22, 0.32, 0.56],
                sky_lower: [0.08, 0.12, 0.20],
                exposure: 0.95,
                fog: FogParams::disabled(),
            };
            let mut lake_src = |path: &str| -> Result<TextureAsset, String> {
                if path == crate::material::MAT_FROZEN_LAKE_TEXTURE {
                    low_contrast_ice_tex()
                } else if path == "Synth.Ice_Nrm" {
                    if use_faceted_nrm {
                        faceted_ice_nrm_tex()
                    } else {
                        solid_tex([255, 128, 128, 255])
                    }
                } else {
                    Err(format!("unexpected {path}"))
                }
            };
            let mut lake_r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plate_plan,
                lake_light,
                &mut lake_src,
            )
            .expect("low-contrast Mat_FrozenLake renderer");
            lake_r.set_ink_outlines(false);
            let cam = FlyCamera::at(
                [-450.0, 0.0, 180.0],
                Rotator {
                    pitch: -6500,
                    yaw: 0,
                    roll: 0,
                },
            );
            let vp = cam.view_projection(96, 96).unwrap();
            lake_r
                .capture(&device, &queue, (96, 96), &vp, cam.position)
                .expect("low-contrast Mat_FrozenLake capture")
        };

        let rgba_faceted = render_low_contrast_lake(true);
        let rgba_flat = render_low_contrast_lake(false);
        let measure_ice_stats = |rgba: &[u8]| -> (f64, f64, f64) {
            let mut lumas = Vec::new();
            let mut dx_sum = 0.0f64;
            let mut dx_count = 0usize;
            for py in 32..84usize {
                for px in 16..80usize {
                    let off = (py * 96 + px) * 4;
                    let y = 0.299 * f64::from(rgba[off])
                        + 0.587 * f64::from(rgba[off + 1])
                        + 0.114 * f64::from(rgba[off + 2]);
                    lumas.push(y);
                    if px + 1 < 80 {
                        let off_r = (py * 96 + (px + 1)) * 4;
                        let yr = 0.299 * f64::from(rgba[off_r])
                            + 0.587 * f64::from(rgba[off_r + 1])
                            + 0.114 * f64::from(rgba[off_r + 2]);
                        dx_sum += (yr - y).abs();
                        dx_count += 1;
                    }
                }
            }
            let mean_y = lumas.iter().sum::<f64>() / (lumas.len() as f64);
            let var_y = lumas
                .iter()
                .map(|&y| {
                    let d = y - mean_y;
                    d * d
                })
                .sum::<f64>()
                / (lumas.len() as f64);
            (mean_y, sqrt_f64(var_y), dx_sum / (dx_count as f64))
        };
        let (mean_f, std_f, dx_f) = measure_ice_stats(&rgba_faceted);
        let (_, std_flat, _) = measure_ice_stats(&rgba_flat);
        let mut max_nrm_diff = 0u8;
        for py in 32..84usize {
            for px in 16..80usize {
                let off = (py * 96 + px) * 4;
                for ch in 0..3 {
                    max_nrm_diff = max_nrm_diff.max(rgba_faceted[off + ch].abs_diff(rgba_flat[off + ch]));
                }
            }
        }
        assert!(
            std_f >= 9.0,
            "Low-contrast 0.066..0.109 Mat_FrozenLake + world-tiled Ice_Nrm must reach stdY >= 9.0, got stdY={std_f:?} (meanY={mean_f:?}, dx={dx_f:?})"
        );
        assert!(
            dx_f >= 0.85,
            "Low-contrast 0.066..0.109 Mat_FrozenLake + world-tiled Ice_Nrm must reach dx >= 0.85, got dx={dx_f:?} (stdY={std_f:?})"
        );
        assert!(
            max_nrm_diff >= 8 && std_f >= 9.0 && dx_f >= 0.85,
            "World-tiled Ice_Nrm must perturb facets cleanly: max_diff={max_nrm_diff}, std_faceted={std_f:?}, std_flat={std_flat:?}, dx={dx_f:?}"
        );

        // (b) sun_occluded c1_lin bounce gate under twilight lightmap_tint:
        //     Warm firelight c0_lin = (1.5, 0.45, 0.15) + strong c1_lin under twilight blue
        //     lightmap_tint must stay strictly warm orange (R > G > B, G - B >= 10, Hue in 15..45 deg,
        //     NOT magenta 340 deg) when ShadowMode::Occluded, while ShadowMode::None preserves
        //     full outdoor c1_lin * lightmap_tint and dim indoor cool metal stays readable blue.
        let wall_quad = {
            let verts = [
                ([0.0, -100.0, -100.0], [0.0, 0.0]),
                ([0.0, 100.0, -100.0], [1.0, 0.0]),
                ([0.0, 100.0, 100.0], [1.0, 1.0]),
                ([0.0, -100.0, 100.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.CabinetWall".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let (tw_tint, sky_tw) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        let render_c1_wall = |shadow_mode: ShadowMode,
                              c0_scale: [f32; 3],
                              c1_scale: [f32; 3],
                              albedo_bgra: [u8; 4],
                              exposure: f32|
         -> [u8; 4] {
            let mut fog = FogParams::disabled();
            fog.lightmap_tint = Some(tw_tint);
            fog.sky_twilight_weight = sky_tw;
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: [0.0; 3],
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure,
                fog,
            };
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [c0_scale, c1_scale],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[255, 255, 255, 0, 255, 255, 255, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.WallMat", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.WallMat".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex(albedo_bgra);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("c1 bounce gate wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };
        let srgb_hue_deg = |px: [u8; 4]| -> f32 {
            let r = f32::from(px[0]);
            let g = f32::from(px[1]);
            let b = f32::from(px[2]);
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let delta = max_c - min_c;
            if delta <= 1e-4 {
                return 0.0;
            }
            let h = if (max_c - r).abs() < 1e-4 {
                60.0 * (((g - b) / delta).rem_euclid(6.0))
            } else if (max_c - g).abs() < 1e-4 {
                60.0 * (((b - r) / delta) + 2.0)
            } else {
                60.0 * (((r - g) / delta) + 4.0)
            };
            h.rem_euclid(360.0)
        };

        // Warm indoor firelight (`c0_lin = (1.5, 0.45, 0.15)`, `c1_lin = 0` inside shadow) stays
        // strictly orange under twilight D_tod, while outdoor dominant bounce (`c1_lin = (0.7, 0.9, 1.4)`)
        // takes full D_tod tint (`basepass_fog_sky_spec.md` §1.2-1.3).
        let warm_occ_white = render_c1_wall(ShadowMode::Occluded, [1.5, 0.45, 0.15], [0.0; 3], [255, 255, 255, 255], 0.3589);
        let warm_unocc_white = render_c1_wall(
            ShadowMode::None,
            [1.5, 0.45, 0.15],
            [0.7, 0.9, 1.4],
            [255, 255, 255, 255],
            0.3589,
        );
        let warm_hue_white = srgb_hue_deg(warm_occ_white);
        assert!(
            warm_occ_white[0] > warm_occ_white[1]
                && warm_occ_white[1] >= warm_occ_white[2].saturating_add(10)
                && (15.0..=45.0).contains(&warm_hue_white),
            "indoor firelight wall (c1=0) must stay strictly orange (R > G >= B+10, H in 15..45 deg), got px={warm_occ_white:?} H={warm_hue_white:?}"
        );
        assert!(
            warm_unocc_white[2] > warm_occ_white[2] + 35,
            "Outdoor mesh with dominant bounce c1_lin must receive full D_tod tint: unocc={warm_unocc_white:?} occ={warm_occ_white:?}"
        );

        // Same warm indoor firelight (`c1 = 0`) on a cool blue-tinted ice wall albedo (BGRA [165, 145, 115, 255]).
        let warm_occ_ice = render_c1_wall(ShadowMode::Occluded, [1.5, 0.45, 0.15], [0.0; 3], [165, 145, 115, 255], 0.3589);
        let warm_hue_ice = srgb_hue_deg(warm_occ_ice);
        assert!(
            warm_occ_ice[0] > warm_occ_ice[1]
                && warm_occ_ice[1] >= warm_occ_ice[2].saturating_add(10)
                && (15.0..=45.0).contains(&warm_hue_ice),
            "sun_occluded cool-albedo ice wall under firelight must stay warm orange out of magenta, got px={warm_occ_ice:?} H={warm_hue_ice:?}"
        );

        // Dim indoor cool metal wall (04_switch): c0_lin = (0.04, 0.08, 0.16) + c1_lin = (0.15, 0.25, 0.45)
        // stays clearly readable and cool blue (B > G > R).
        let cool_occ_metal = render_c1_wall(
            ShadowMode::Occluded,
            [0.04, 0.08, 0.16],
            [0.15, 0.25, 0.45],
            [160, 160, 160, 255],
            0.85,
        );
        assert!(
            cool_occ_metal[2] >= 55 && cool_occ_metal[2] > cool_occ_metal[1] && cool_occ_metal[1] > cool_occ_metal[0],
            "sun_occluded dim cool indoor metal wall must stay readable cool blue (B > G > R), got {cool_occ_metal:?}"
        );
        // (c) Short-range twilight HeightFog blue-excess tempering on sun_occluded indoor firelit wall:
        //     Active HDR horizon-boosted twilight HeightFog (`color = [0.128, 0.390, 2.651]`,
        //     `density = 0.000195`, `max_opacity = 0.92`) at d = 220 uu must NOT push warm orange
        //     firelight into magenta (`G - B >= 10`, Hue in 10..45 deg), while distant horizon fog
        //     (`fog_factor >= 0.52`) stays un-tempered HDR twilight blue.
        let render_fog_wall = |dist_x: f32, shadow_mode: ShadowMode, c0_scale: [f32; 3]| -> [u8; 4] {
            let mut fog = FogParams {
                density: 0.000195,
                max_opacity: 0.92,
                color: [0.128, 0.390, 2.651],
                ..FogParams::disabled()
            };
            fog.lightmap_tint = Some(tw_tint);
            fog.sky_twilight_weight = sky_tw;
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: [0.0; 3],
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 0.3589,
                fog,
            };
            let scale_yz = (dist_x / 200.0).max(1.0);
            let affine = Placement::new(
                [dist_x, 0.0, 0.0],
                Rotator::default(),
                1.0,
                [1.0, scale_yz, scale_yz],
            )
            .affine()
            .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [c0_scale, [0.02, 0.02, 0.02]],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[255, 255, 255, 0, 255, 255, 255, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.FogWallMat", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.FogWallMat".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex([200, 200, 200, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("short-range twilight fog wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };
        let near_fire_wall = render_fog_wall(220.0, ShadowMode::Occluded, [1.5, 0.45, 0.15]);
        let near_fire_hue = srgb_hue_deg(near_fire_wall);
        assert!(
            near_fire_wall[0] > near_fire_wall[1]
                && near_fire_wall[1] >= near_fire_wall[2].saturating_add(10)
                && (10.0..=45.0).contains(&near_fire_hue),
            "Short-range twilight HeightFog at d=220uu on sun_occluded firelit wall must stay warm orange (R > G >= B+10, H in 10..45 deg), got px={near_fire_wall:?} H={near_fire_hue:?}"
        );
        let far_horizon_wall = render_fog_wall(5500.0, ShadowMode::None, [0.05, 0.05, 0.05]);
        assert!(
            far_horizon_wall[2] > far_horizon_wall[1] + 20 && far_horizon_wall[2] >= 170,
            "Distant twilight horizon fog (d=5500uu, fog_factor>=0.52) must preserve full HDR horizon blue, got {far_horizon_wall:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn sanctuary_daylight_vs_twilight_sun_occluded_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, InstanceLight, LightMode,
            LightingSlot, MeshData, SectionRange, ShadowMode, Vertex, instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let pixels = bgra.repeat(16);
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(&pixels);
            payload.extend(words(&[4, 4]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };

        let half = 100.0f32;
        let wall_quad = {
            let corners = [
                ([-half, -half], [0.0, 0.0]),
                ([half, -half], [1.0, 0.0]),
                ([half, half], [1.0, 1.0]),
                ([-half, half], [0.0, 1.0]),
            ];
            let verts = corners
                .map(|([y, z], uv)| Vertex {
                    position: [0.0, y, z],
                    normal: [-1.0, 0.0, 0.0],
                    uv,
                    lightmap_uv: uv,
                })
                .to_vec();
            MeshData {
                path: "Synth.DaylightWall".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };

        let render_wall = |shadow_mode: ShadowMode,
                           sun_rgb: [f32; 3],
                           c0_scale: [f32; 3],
                           c1_scale: [f32; 3],
                           twilight: Option<([f32; 3], f32)>|
         -> [u8; 4] {
            let mut fog = FogParams::disabled();
            if let Some((tint, tw)) = twilight {
                fog.lightmap_tint = Some(tint);
                fog.sky_twilight_weight = tw;
            }
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: sun_rgb,
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 0.45,
                fog,
            };
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [c0_scale, c1_scale],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[255, 255, 255, 0, 255, 255, 255, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.IndoorWall", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.constant = None;
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.IndoorWall".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| build_solid_tex([220, 220, 220, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("daylight vs twilight wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        // 1. Static daylight (Sanctuary_P, twilight == 0.0):
        //    Warm indoor bounce c1_lin = [0.65, 0.55, 0.35], modest c0_lin = [0.08, 0.08, 0.08].
        //    (a) sun_occluded MUST still block direct sunlight (sun=[0] vs sun=[4] bit-identical).
        let no_sun = [0.0f32; 3];
        let bright_sun = [4.0f32; 3];
        let dim_c0 = [0.08f32; 3];
        let warm_c1 = [0.65f32, 0.55, 0.35];
        let zero_c1 = [0.0f32; 3];
        let day_occ_no_sun = render_wall(ShadowMode::Occluded, no_sun, dim_c0, warm_c1, None);
        let day_occ_bright_sun = render_wall(ShadowMode::Occluded, bright_sun, dim_c0, warm_c1, None);
        assert_eq!(
            day_occ_no_sun, day_occ_bright_sun,
            "static daylight sun_occluded must still block direct sun (visible == 0.0)"
        );
        //    (b) sun_occluded MUST preserve 100% of baked c1_lin bounce (exact match with unoccluded
        //        when direct sun == 0, and far brighter than crushed c1_lin).
        let day_unocc_no_sun = render_wall(ShadowMode::None, no_sun, dim_c0, warm_c1, None);
        let day_zero_c1 = render_wall(ShadowMode::Occluded, no_sun, dim_c0, zero_c1, None);
        assert_eq!(
            day_occ_no_sun, day_unocc_no_sun,
            "static daylight sun_occluded must preserve 100% of baked c1_lin bounce"
        );
        assert!(
            day_occ_no_sun[0] > day_zero_c1[0] + 60,
            "static daylight sun_occluded must retain full warm bounce: with_c1={day_occ_no_sun:?}, zero_c1={day_zero_c1:?}"
        );

        // 2. Glacial twilight (D_tod blue tint on LM1 only):
        //    Indoor firelight wall (c0 warm, c1 = 0) stays strictly warm orange while outdoor wall
        //    with dominant bounce c1 receives full cool twilight D_tod tint.
        let tw = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        let fire_c0 = [1.2f32, 0.40, 0.12];
        let cool_c1 = [0.7f32, 0.9, 1.4];
        let tw_occ = render_wall(ShadowMode::Occluded, no_sun, fire_c0, zero_c1, Some(tw));
        let tw_unocc = render_wall(ShadowMode::None, no_sun, fire_c0, cool_c1, Some(tw));
        assert!(
            tw_occ[0] > tw_occ[1] && tw_occ[1] >= tw_occ[2].saturating_add(15),
            "indoor firelight wall (c1=0) must stay strictly warm orange, got {tw_occ:?}"
        );
        assert!(
            tw_unocc[2] > tw_occ[2] + 35,
            "outdoor wall with dominant bounce must receive cool D_tod tint: unocc={tw_unocc:?} occ={tw_occ:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn sanctuary_world_map_mountain_vcolor_and_decal_gpu() {
        use crate::draw::{
            Batch, BatchKey, DecalProjection, DiffuseCandidate, DrawPlan, Instance, LightingSlot,
            MeshData, SectionRange, Vertex, append_allowlisted_decal_quads, instances_world_bounds,
        };
        use crate::frame::Placement;
        use crate::material::{
            DMAT_GRAFITTO_BURRITO_PATH, MAT_MOUNTAIN_DISTANT_PATH, MAT_MOUNTAIN_ROCK_TEXTURE,
            MAT_MOUNTAIN_SNOW_TEXTURE, MAT_WORLD_MAP_PATH, MAT_WORLD_MAP_TEXTURE,
            pack_master_world_vcolor_specular_power,
        };
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| build_rgba_tex(4, 4, &bgra.repeat(16));

        let facing_quad = |normal: [f32; 3]| {
            let half = 100.0f32;
            let corners = [
                ([-half, half], [0.0, 0.0]),
                ([half, half], [1.0, 0.0]),
                ([half, -half], [1.0, 1.0]),
                ([-half, -half], [0.0, 1.0]),
            ];
            let verts = corners
                .map(|([y, z], uv)| Vertex {
                    position: [0.0, y, z],
                    normal,
                    uv,
                    lightmap_uv: uv,
                })
                .to_vec();
            MeshData {
                path: "Synth.Quad".into(),
                vertices: verts,
                // CCW winding when viewed from -X (camera at origin looking +X) so `front_facing == true`.
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: false,
            }
        };
        let luma = |px: [u8; 4]| -> f32 {
            0.299 * f32::from(px[0]) + 0.587 * f32::from(px[1]) + 0.114 * f32::from(px[2])
        };

        // 1. Mat_WorldMap 3-channel mask colorization:
        //    4 quadrants in WorldMap_Comp (BGRA):
        //      TL (u<0.5, v<0.5): (0,0,0) ocean -> pale cyan backing (B > G > R, non-black)
        //      TR (u>=0.5, v<0.5): R=255 land   -> brighter holographic cyan (B > G > R, brighter than ocean)
        //      BL (u<0.5, v>=0.5): G=255 grid   -> dark teal grid (much darker than ocean, not bright green)
        //      BR (u>=0.5, v>=0.5): B=255 mark  -> dark teal marker (much darker than ocean)
        let wm_tex = || {
            let mut px = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let bgra = match (x >= 8, y >= 8) {
                        (false, false) => [0, 0, 0, 255],
                        (true, false) => [0, 0, 255, 255],
                        (false, true) => [0, 255, 0, 255],
                        (true, true) => [255, 0, 0, 255],
                    };
                    px.extend_from_slice(&bgra);
                }
            }
            build_rgba_tex(16, 16, &px)
        };
        let wm_quad = facing_quad([-1.0, 0.0, 0.0]);
        let mut wm_mat = constant_slot(MAT_WORLD_MAP_PATH, [0.28, 0.85, 0.95], Blend::Opaque);
        wm_mat.constant = None;
        wm_mat.diffuse = vec![DiffuseCandidate {
            path: MAT_WORLD_MAP_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        wm_mat.emissive_candidates = vec![DiffuseCandidate {
            path: MAT_WORLD_MAP_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        wm_mat.emissive_color = [0.55, 2.40, 3.20];
        let wm_affine = Placement::new([180.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let wm_insts = vec![Instance::new(&wm_affine)];
        let wm_bounds = instances_world_bounds(wm_quad.local_bounds(), &wm_insts);
        let wm_plan = DrawPlan {
            meshes: vec![wm_quad.clone()],
            slots: vec![wm_mat],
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
                instances: wm_insts,
                bounds: wm_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut wm_src = |_: &str| wm_tex();
        let mut wm_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &wm_plan,
            Lighting::viewer(),
            &mut wm_src,
        )
        .expect("Mat_WorldMap renderer");
        wm_r.set_ink_outlines(false);
        let cam = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = cam.view_projection(64, 64).unwrap();
        let wm_rgba = wm_r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
        let sample_px = |rgba: &[u8], x: usize, y: usize| -> [u8; 4] {
            let o = (y * 64 + x) * 4;
            [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
        };
        let ocean = sample_px(&wm_rgba, 20, 20);
        let land = sample_px(&wm_rgba, 44, 20);
        let grid = sample_px(&wm_rgba, 20, 44);
        let mark = sample_px(&wm_rgba, 44, 44);
        assert!(
            ocean[2] > ocean[1] && ocean[1] > ocean[0] && ocean[2] >= 120,
            "Mat_WorldMap ocean (0,0,0) must render pale cyan backing, got {ocean:?}"
        );
        assert!(
            land[2] > land[1] && land[1] > land[0] && luma(land) > luma(ocean) + 25.0,
            "Mat_WorldMap R land must render brighter cyan (never red): land={land:?} ocean={ocean:?}"
        );
        assert!(
            luma(grid) + 40.0 < luma(ocean) && grid[2] >= grid[0],
            "Mat_WorldMap G grid must render dark teal (never neon green): grid={grid:?} ocean={ocean:?}"
        );
        assert!(
            luma(mark) + 35.0 < luma(ocean) && mark[2] >= mark[0],
            "Mat_WorldMap B markers must render dark teal: mark={mark:?} ocean={ocean:?}"
        );

        // 2. Master_World OverrideVertexColors subtle modulation + zero regression without override colors:
        let render_mw = |override_colors: Option<Vec<[u8; 4]>>| -> [u8; 4] {
            let mut mw_mat = constant_slot("Prop_SancBuildings_02.Material.Mati_Test", [1.0; 3], Blend::Opaque);
            mw_mat.constant = None;
            mw_mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.Wall".into(),
                priority: 100,
                stub: false,
            }];
            mw_mat.specular_power = pack_master_world_vcolor_specular_power(24.0);
            let lightings = override_colors
                .as_ref()
                .map(|c| {
                    vec![LightingSlot {
                        textures: [None, None],
                        shadow: None,
                        samples: None,
                        override_colors: Some(c.clone()),
                        shadow_1d: None,
                    }]
                })
                .unwrap_or_default();
            let insts = vec![Instance::new(&wm_affine)];
            let bounds = instances_world_bounds(wm_quad.local_bounds(), &insts);
            let plan = DrawPlan {
                meshes: vec![wm_quad.clone()],
                slots: vec![mw_mat],
                lightings,
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: override_colors.as_ref().map(|_| 0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: insts,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex([200, 200, 200, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                Lighting::viewer(),
                &mut src,
            )
            .expect("Master_World vcolor renderer");
            r.set_ink_outlines(false);
            let rgba = r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
            sample_px(&rgba, 32, 32)
        };
        let mw_none = render_mw(None);
        let mw_white = render_mw(Some(vec![[255, 255, 255, 255]; 4]));
        let mw_dark_rust = render_mw(Some(vec![[20, 60, 140, 255]; 4]));
        assert_eq!(
            mw_none, mw_white,
            "Master_World with white OverrideVertexColors must be bit-identical to no OverrideVertexColors"
        );
        assert!(
            luma(mw_dark_rust) < luma(mw_none) - 8.0 && luma(mw_dark_rust) > luma(mw_none) * 0.65,
            "Master_World dark rust OverrideVertexColors must modulate subtly without black crush: dark={mw_dark_rust:?} base={mw_none:?}"
        );
        assert!(
            mw_dark_rust[0] > mw_dark_rust[2],
            "warm rust OverrideVertexColors must shift tint slightly warmer: dark={mw_dark_rust:?}"
        );

        // 3. Mat_MountainDistant rock/snow blend: flat upward cap blends strongly toward bright snow,
        //    steep cliff face keeps darker rock.
        let render_mountain = |normal: [f32; 3]| -> [u8; 4] {
            let quad = facing_quad(normal);
            let mut md_mat = constant_slot(MAT_MOUNTAIN_DISTANT_PATH, [1.0; 3], Blend::Opaque);
            md_mat.constant = None;
            md_mat.diffuse = vec![
                DiffuseCandidate {
                    path: MAT_MOUNTAIN_ROCK_TEXTURE.into(),
                    priority: 100,
                    stub: false,
                },
                DiffuseCandidate {
                    path: MAT_MOUNTAIN_SNOW_TEXTURE.into(),
                    priority: -10,
                    stub: false,
                },
            ];
            let insts = vec![Instance::new(&wm_affine)];
            let bounds = instances_world_bounds(quad.local_bounds(), &insts);
            let plan = DrawPlan {
                meshes: vec![quad],
                slots: vec![md_mat],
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
                    instances: insts,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |p: &str| {
                if p == MAT_MOUNTAIN_ROCK_TEXTURE {
                    solid_tex([55, 65, 80, 255])
                } else {
                    solid_tex([245, 240, 235, 255])
                }
            };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                Lighting {
                    sun_direction: [0.0, 0.0, 1.0],
                    sun: [0.0; 3],
                    sky_upper: [0.45, 0.45, 0.45],
                    sky_lower: [0.45, 0.45, 0.45],
                    exposure: 0.75,
                    fog: FogParams::disabled(),
                },
                &mut src,
            )
            .expect("Mat_MountainDistant renderer");
            r.set_ink_outlines(false);
            let rgba = r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
            sample_px(&rgba, 32, 32)
        };
        let cliff_px = render_mountain([-1.0, 0.0, 0.0]);
        let cap_px = render_mountain([0.0, 0.0, 1.0]);
        assert!(
            luma(cap_px) > luma(cliff_px) + 45.0,
            "Mat_MountainDistant upward cap must blend to bright snow vs steep cliff rock: cap={cap_px:?} cliff={cliff_px:?}"
        );

        // 4. Synthetic allowlisted DecalActor (DMat_GrafittoBurrito) projection on a bright wall:
        //    white atlas margins discard cleanly (wall untouched); dark center stroke paints crisp dark ink.
        let decal_tex = || {
            let stroke_px = [15u8, 15, 15, 255];
            let bg_px = [255u8, 255, 255, 255];
            let mut px = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let is_stroke = (6..10).contains(&x) && (6..10).contains(&y);
                    px.extend_from_slice(if is_stroke { &stroke_px } else { &bg_px });
                }
            }
            build_rgba_tex(16, 16, &px)
        };
        let mut wall_mat = constant_slot("Synth.BrightWall", [1.0; 3], Blend::Opaque);
        wall_mat.constant = None;
        wall_mat.diffuse = vec![DiffuseCandidate {
            path: "Tex.BrightWall".into(),
            priority: 100,
            stub: false,
        }];
        let wall_insts = vec![Instance::new(&wm_affine)];
        let wall_bounds = instances_world_bounds(wm_quad.local_bounds(), &wall_insts);
        let mut decal_plan = DrawPlan {
            meshes: vec![wm_quad.clone()],
            slots: vec![wall_mat],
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
                instances: wall_insts,
                bounds: wall_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let added = append_allowlisted_decal_quads(
            &mut decal_plan,
            &[DecalProjection {
                level: "Synth_P".into(),
                material: DMAT_GRAFITTO_BURRITO_PATH.into(),
                texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
                hit_location: [180.0, 0.0, 0.0],
                hit_normal: [-1.0, 0.0, 0.0],
                hit_tangent: [0.0, 1.0, 0.0],
                hit_binormal: [0.0, 0.0, 1.0],
                width: 140.0,
                height: 140.0,
                tile_x: 1.0,
                tile_y: 1.0,
                offset_x: 0.0,
                offset_y: 0.0,
                decal_rotation_deg: 0.0,
            }],
            &[],
        );
        assert_eq!(added, 1);
        let mut decal_src = |p: &str| {
            if p == "Prop_Decals.GraffitoBurrito_Dif" {
                decal_tex()
            } else {
                solid_tex([220, 220, 220, 255])
            }
        };
        let mut decal_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &decal_plan,
            Lighting::viewer(),
            &mut decal_src,
        )
        .expect("Grafitto decal renderer");
        decal_r.set_ink_outlines(false);
        let decal_rgba = decal_r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
        let wall_margin = sample_px(&decal_rgba, 12, 32);
        let decal_bg = sample_px(&decal_rgba, 22, 32);
        let decal_ink = sample_px(&decal_rgba, 32, 32);
        assert_eq!(
            decal_bg, wall_margin,
            "white background of GrafittoBurrito_Dif must discard cleanly leaving wall untouched: bg={decal_bg:?} wall={wall_margin:?}"
        );
        assert!(
            luma(decal_ink) + 50.0 < luma(wall_margin),
            "dark stroke of GrafittoBurrito_Dif must composite crisp dark ink onto wall: ink={decal_ink:?} wall={wall_margin:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn switch_dome_emissive_renders_bloom_bright_green_over_stub_while_non_switch_stays_dark_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MeshData, SectionRange, Vertex,
            instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let quad = {
            let half = 60.0f32;
            let verts = [
                ([0.0, -half, -half], [0.0, 0.0]),
                ([0.0, half, -half], [1.0, 0.0]),
                ([0.0, half, half], [1.0, 1.0]),
                ([0.0, -half, half], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.SwitchDomeQuad".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: false,
            }
        };
        let render_with_stub_emissive = |mat_path: &str, emissive_color: [f32; 3]| -> [u8; 4] {
            let mut slot = constant_slot(mat_path, [1.0, 1.0, 1.0], Blend::Opaque);
            slot.constant = None;
            slot.diffuse = vec![DiffuseCandidate {
                path: "Tex.DarkSwitchHousing".into(),
                priority: 100,
                stub: false,
            }];
            slot.emissive_candidates = vec![DiffuseCandidate {
                path: "Common_Textures.Stub.StubBlack_Gray".into(),
                priority: 100,
                stub: true,
            }];
            slot.emissive_color = emissive_color;
            let affine = Placement::new([180.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = instances_world_bounds(quad.local_bounds(), &instances);
            let plan = DrawPlan {
                meshes: vec![quad.clone()],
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
            // Pitch-dark room (zero sun/sky) so only emissive can light the quad.
            let dark_room = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: [0.0; 3],
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 1.0,
                fog: FogParams::disabled(),
            };
            let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
                use ow_package::package::Package;
                use ow_package::testkit::{PackageBuilder, words};
                let pixels = bgra.repeat(16);
                let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
                let mut b = PackageBuilder::new_empty();
                b.names(["None"]);
                let class = b.add_import("Core", "Class", 0, "Texture2D");
                let mut payload = words(&[0]);
                let detail = b.fname("EPixelFormat", 0);
                let value = b.fname("PF_A8R8G8B8", 0);
                payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
                payload.extend(b.none());
                payload.extend(vec![0u8; 16]);
                payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
                payload.extend_from_slice(&pixels);
                payload.extend(words(&[4, 4]));
                b.add_export(class, "Probe", payload);
                let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                    .map_err(|e| e.to_string())?;
                ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                    .map_err(|e| e.to_string())
            };
            let mut src = |_: &str| solid_tex([12, 12, 12, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                dark_room,
                &mut src,
            )
            .expect("switch dome emissive renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let green_dome = render_with_stub_emissive(
            "Prop_Switches.Materials.Mati_Button_GreenGlow",
            crate::material::SWITCH_DOME_GREEN_EMISSIVE,
        );
        let non_switch = render_with_stub_emissive(
            "Synth.NonSwitchStubMaterial",
            crate::material::SWITCH_DOME_GREEN_EMISSIVE,
        );
        assert!(
            green_dome[1] >= 220 && green_dome[1] > green_dome[0].saturating_add(120),
            "GenericButton green dome must emit vivid glowing neon green even with StubBlack_Gray p_emissive, got {green_dome:?}"
        );
        assert!(
            non_switch[0] <= 2 && non_switch[1] <= 2 && non_switch[2] <= 2,
            "non-switch material with stub-only p_emissive must remain dark, got {non_switch:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn wave4_daytime_clouds_sun_glow_twilight_sky_ice_cracks_and_terrain_sync_gpu() {
        use crate::draw::{
            Batch, BatchKey, DrawPlan, Instance, MeshData, SectionRange, Vertex,
            instances_world_bounds,
        };
        use crate::frame::Placement;
        use crate::lighting::{DynamicLight, DynamicLightKind};
        use ow_core::units::Rotator;

        // 1. WGSL contract checks for exact Mat_SkyTimeOfDay_Master & FrozenLake cracks.
        assert!(
            SHADER.contains("let horiz_mult = select(0.20109, globals.celestial_b.w, globals.celestial_b.w > 0.0);"),
            "Mat_SkyTimeOfDay_Master must apply Horizion_track_color_multiplier (0.20109)"
        );
        assert!(
            SHADER.contains("let c_grad = (0.25 * sky_t0 + 0.25 * sky_tu + 0.50 * sky_tv) * horiz_mult;"),
            "Mat_SkyTimeOfDay_Master must perform 3-tap sky blur"
        );
        assert!(
            SHADER.contains("raw_ice * frost_mod * material.color.rgb + crack_frost_tint"),
            "Mat_FrozenLake crack_frost_tint must be added after dark-blue material.color modulation"
        );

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            build_rgba_tex(4, 4, &bgra.repeat(16))
        };

        // 2. Daytime bright clouds & sun forward-scatter glow vs Glacial lavender-free twilight sky.
        let mk_vert = |y: f32, z: f32, u: f32, v: f32| Vertex {
            position: [0.0, y, z],
            normal: [-1.0, 0.0, 0.0],
            uv: [u, v],
            lightmap_uv: [0.0; 2],
        };
        let half_w = 300.0;
        let z_bot = -200.0;
        let z_top = 260.0;
        let sky_quad = MeshData {
            path: "Synth.Wave4SkyQuad".into(),
            vertices: vec![
                mk_vert(-half_w, z_bot, 0.0, 1.0),
                mk_vert(half_w, z_bot, 1.0, 1.0),
                mk_vert(half_w, z_top, 1.0, 0.0),
                mk_vert(-half_w, z_top, 0.0, 0.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let mut sky_slot = constant_slot("Synth.Wave4Sky", [1.0; 3], Blend::Opaque);
        sky_slot.constant = None;
        sky_slot.unlit = true;
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.SkyStrip".into(),
            clouds: "Tex.SkyClouds".into(),
            time_of_day: 128.0,
            sky_brightness: 1.0,
            cloud_brightness: 0.45,
            cloud_cap_opacity: 1.0,
        });
        let sky_affine = Placement::new([200.0, 0.0, 20.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let sky_insts = vec![Instance::new(&sky_affine)];
        let sky_bounds = instances_world_bounds(sky_quad.local_bounds(), &sky_insts);
        let sky_plan = DrawPlan {
            meshes: vec![sky_quad],
            slots: vec![sky_slot],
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
                instances: sky_insts,
                bounds: sky_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        // Strip: top rows = mid blue sky, bottom row (`SKY_HORIZON_ROW = 0.95`) = bright white cloud tint.
        let strip_tex = || {
            let mut px = Vec::with_capacity(4 * 16 * 4);
            for y in 0..16u32 {
                let bgra = if y >= 14 { [245, 242, 235, 255] } else { [170, 105, 55, 255] };
                for _ in 0..4 {
                    px.extend_from_slice(&bgra);
                }
            }
            build_rgba_tex(4, 16, &px)
        };
        let render_sky = |lighting: Lighting| -> [u8; 4] {
            let mut src = |p: &str| {
                if p == "Tex.SkyStrip" {
                    strip_tex()
                } else {
                    // Dense cloud mask (`R = 255` -> `cloud = 1.0`).
                    solid_tex([255, 255, 255, 255])
                }
            };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &sky_plan,
                lighting,
                &mut src,
            )
            .expect("wave4 sky renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(48, 48).unwrap();
            let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 48 + 24) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let day_toward_sun = Lighting {
            sun_direction: [0.96, 0.0, 0.28],
            sun: [1.0, 0.96, 0.88],
            sky_upper: [0.25, 0.40, 0.65],
            sky_lower: [0.1, 0.1, 0.1],
            exposure: 1.0,
            fog: {
                let mut f = FogParams::disabled();
                f.sunlit_horizon_glow = 1.0;
                f
            },
        };
        let day_away_sun = Lighting {
            sun_direction: [-0.96, 0.0, 0.28],
            ..day_toward_sun
        };
        let mut tw_fog = FogParams::disabled();
        tw_fog.lightmap_tint = Some([0.45, 0.62, 1.0]);
        tw_fog.sky_twilight_weight = 0.85;
        let twilight_sky = Lighting {
            fog: tw_fog,
            ..day_away_sun
        };
        let px_day_sun = render_sky(day_toward_sun);
        let px_day_away = render_sky(day_away_sun);
        let px_twilight = render_sky(twilight_sky);
        assert!(
            px_day_away[0] >= 170 && px_day_away[1] >= 180 && px_day_away[2] >= 200,
            "daytime additive Mat_SkyTimeOfDay_Master clouds must render bright sky, got {px_day_away:?}"
        );
        assert!(
            px_day_sun[0] > px_day_away[0].saturating_add(15),
            "daytime sky looking toward sun must add forward-scatter solar halo glow: sun={px_day_sun:?} away={px_day_away:?}"
        );
        assert!(
            px_twilight[2] >= px_twilight[1] && px_twilight[2] >= px_twilight[0],
            "blue sky strip must stay cool blue (B >= G, B >= R), got {px_twilight:?}"
        );

        // 3. SceneRenderer::terrain_mut() and sync_terrain_dynamic_lights_and_twilight() forward
        //    both dynamic lights and twilight weight into TerrainRenderer.
        let mut tex_src = |_: &str| solid_tex([180, 180, 180, 255]);
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &sky_plan,
            twilight_sky,
            &mut tex_src,
        )
        .expect("wave4 terrain sync renderer");
        let terrain = TerrainRenderer::from_meshes(
            &device,
            &queue,
            r.scene_color_format(),
            &[],
            &mut tex_src,
        )
        .expect("synthetic TerrainRenderer");
        r.set_terrain(Some(terrain));
        assert!(r.terrain_mut().is_some());
        let test_light = DynamicLight {
            level: "Synth".into(),
            path: "Transient.Wave4Lamp".into(),
            kind: DynamicLightKind::Point,
            position: [220.0, 0.0, 40.0],
            direction: [0.0, 0.0, -1.0],
            color: [1.0, 0.6, 0.2],
            brightness: 4.0,
            radius: 500.0,
            falloff_exponent: 2.0,
            inner_cone_deg: 0.0,
            outer_cone_deg: 44.0,
            is_static_baked: false,
        };
        r.set_dynamic_lights(&queue, &[test_light]);
        r.sync_terrain_dynamic_lights_and_twilight(&queue);
        let t_ref = r.terrain().expect("attached terrain");
        assert_eq!(t_ref.dynamic_light_count(), 1);
        assert!((t_ref.twilight_weight() - 0.85).abs() < 1e-5);
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn hdr_blue_fog_guard_persists_at_zero_twilight_and_leaves_sanctuary_invariant() {
        // 1. Warm sunrise (`twilight == 0.0`) with Kismet-locked HDR-blue height fog (`B = 2.648`):
        //    `hdr_blue_fog` must stay `1.0`, keeping short-range (`factor <= 0.04`) blue overshoot
        //    tempered to luminous pale arctic cyan-blue (`~[0.10, 0.31, 0.95]`, NOT dark slate) and
        //    `sun_occluded` `0.08x` tunnel attenuation active, while mid-range (`factor >= 0.22`,
        //    `600..3000 uu` snowfields) restores full luminous arctic blizzard mist!
        let hdr_fog = [0.128f32, 0.390, 2.648];
        let (occ_rgb, occ_factor, hdr_w, guard_w) =
            eval_near_hdr_blue_fog_guard(0.0, hdr_fog, 0.04, 0.35, true);
        assert!(
            (hdr_w - 1.0).abs() < 1e-5 && (guard_w - 1.0).abs() < 1e-5,
            "HDR-blue fog must engage fog_guard even at twilight==0: hdr={hdr_w:?} guard={guard_w:?}"
        );
        assert!(
            (0.09..=0.14).contains(&occ_rgb[0])
                && (0.28..=0.40).contains(&occ_rgb[1])
                && (0.85..=1.05).contains(&occ_rgb[2]),
            "short-range HDR blue fog must temper to luminous arctic cyan-blue (~[0.10, 0.31, 0.95]), got {occ_rgb:?}"
        );
        assert!(
            occ_factor < 0.005,
            "sun_occluded short-range fog factor must stay attenuated 0.08x (~0.0032), got {occ_factor:?}"
        );
        // Mid-range snowfield (`raw_fog_factor >= 0.22`) restores full luminous arctic mist.
        let (mid_rgb, mid_factor, _, _) =
            eval_near_hdr_blue_fog_guard(0.0, hdr_fog, 0.25, 0.35, false);
        assert_eq!(mid_rgb, hdr_fog);
        assert!((mid_factor - 0.25).abs() < 1e-5);
        // Distant horizon (`raw_fog_factor = 0.65`) stays untouched by near tempering.
        let (far_rgb, far_factor, _, _) =
            eval_near_hdr_blue_fog_guard(0.0, hdr_fog, 0.65, 0.35, true);
        assert_eq!(far_rgb, hdr_fog);
        assert!((far_factor - 0.65).abs() < 1e-5);

        // 2. Non-HDR daylight map (e.g. `Sanctuary_P`, `fog.color.b <= 0.82`, `twilight == 0.0`):
        //    `hdr_blue_fog == 0.0`, `fog_guard == 0.0` -> 100% invariant.
        let sanct_fog = [0.42f32, 0.54, 0.82];
        let (s_rgb, s_factor, s_hdr, s_guard) =
            eval_near_hdr_blue_fog_guard(0.0, sanct_fog, 0.12, 0.50, true);
        assert_eq!(s_hdr, 0.0);
        assert_eq!(s_guard, 0.0);
        assert_eq!(s_rgb, sanct_fog);
        assert!((s_factor - 0.12).abs() < 1e-5);

        // 3. Cyan-chromaticity slate guard + bounded sky-hemisphere indirect fill floor on
        //    `sun_occluded` archway meshes in warm sunrise (`lightmap_tint == [1,1,1]`) vs `Sanctuary_P`.
        let dark_cyan_c0 = [0.0002f32, 0.0080, 0.0124];
        let sunrise_sky_hemi = [0.22f32, 0.16, 0.24];
        let lifted = apply_sun_occluded_sky_fill_floor(dark_cyan_c0, sunrise_sky_hemi, 0.8, true, hdr_fog);
        assert!(
            lifted[0] > dark_cyan_c0[0] && lifted[0] <= 0.055 && lifted[2] <= 0.055,
            "sun_occluded tunnel floor must lift pitch-black crevices within <= 0.055 bound: {lifted:?}"
        );
        // Already-lit indoor wall (`>= 0.08`) is completely untouched by the floor.
        let lit_indoor = [0.18f32, 0.14, 0.10];
        assert_eq!(
            apply_sun_occluded_sky_fill_floor(lit_indoor, sunrise_sky_hemi, 1.0, true, hdr_fog),
            lit_indoor
        );
        // `Sanctuary_P` (`fog.color.b <= 0.82`) is 100% untouched by both floor and sunrise cyan guard.
        assert_eq!(
            apply_sun_occluded_sky_fill_floor(dark_cyan_c0, sunrise_sky_hemi, 1.0, true, sanct_fog),
            dark_cyan_c0
        );
        let neutral_tint = [1.0f32, 1.0, 1.0];
        let sunrise_exp = 0.35f32;
        assert_eq!(
            apply_twilight_shadow_slate_guard_with_fog(dark_cyan_c0, neutral_tint, sunrise_exp, true, sanct_fog),
            dark_cyan_c0
        );
        // On HDR-blue fog map in warm sunrise (`lightmap_tint == [1,1,1]`), cyan-baked `c0_lin`
        // (`c0.b > c0.r * 2.0`) is balanced into neutral slate instead of saturated cyan.
        let guarded_sunrise =
            apply_twilight_shadow_slate_guard_with_fog(dark_cyan_c0, neutral_tint, sunrise_exp, true, hdr_fog);
        assert!(
            guarded_sunrise[0] >= guarded_sunrise[2] * 0.65,
            "sunrise cyan-baked sun_occluded lightmap must lift to neutral slate: {guarded_sunrise:?}"
        );

        // 4. Verify fullscreen HEIGHT_FOG_SHADER carries exact BL2 1/ln(2) inscattering, sharp ceiling,
        //    and ExtinctionDistance -> T = 0.0 (no invented near-fog guard hacks in SHADER).
        assert!(HEIGHT_FOG_SHADER.contains("const INV_LN2: f32 = 1.44269504;"));
        assert!(HEIGHT_FOG_SHADER.contains("if (ext_dist > 0.0 && path >= ext_dist)"));
        assert!(HEIGHT_FOG_SHADER.contains("let t_top = eval_classic_slab_t("));
        assert!(!SHADER.contains("let hdr_blue_fog ="), "invented hdr_blue_fog hack must be removed from SHADER");
    }

    #[test]
    fn gpu_texture_disk_cache_roundtrip_manifest_invalidation_and_corruption_recovery() {
        // Default disk cache is disabled in unit tests unless an explicit dir is supplied.
        assert!(GpuTextureDiskCache::default_dir().is_none());

        let seq = TEX_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ow_tex_disk_cache_test_{}_{}",
            std::process::id(),
            seq
        ));
        let src_file = root.join("Textures.synthetic");
        let cache_dir = root.join("tex_v1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&src_file, b"synthetic-tfc-v1").unwrap();

        let stamp = SourceFileStamp::from_path(&src_file).expect("source stamp");
        assert!(stamp.matches_disk());

        let mut entries: DetMap<String, CachedGpuTexture> = DetMap::new();
        entries.insert(
            "Pkg.TexRgba".into(),
            CachedGpuTexture {
                format: CachedTextureFormat::Rgba8,
                mips: vec![
                    CachedTextureMip {
                        width: 2,
                        height: 2,
                        data: (0u8..16).map(|i| if i % 4 == 3 { 255 } else { (i + 1) * 10 }).collect(),
                    },
                    CachedTextureMip {
                        width: 1,
                        height: 1,
                        data: vec![55, 65, 75, 255],
                    },
                ],
                opaque: Some(true),
            },
        );
        entries.insert(
            "Pkg.TexBc1".into(),
            CachedGpuTexture {
                format: CachedTextureFormat::Bc1,
                mips: vec![CachedTextureMip {
                    width: 4,
                    height: 4,
                    data: vec![0x1f, 0xf8, 0x00, 0x00, 0xaa, 0x55, 0xaa, 0x55],
                }],
                opaque: Some(true),
            },
        );
        entries.insert(
            "Pkg.TexBc3".into(),
            CachedGpuTexture {
                format: CachedTextureFormat::Bc3,
                mips: vec![CachedTextureMip {
                    width: 4,
                    height: 4,
                    data: vec![0x80u8; 16],
                }],
                opaque: Some(false),
            },
        );

        let cache = GpuTextureDiskCache::at_dir(&cache_dir);
        let key = "texpack_synthetic_01";
        let pack_path = cache
            .save_pack(key, std::slice::from_ref(&stamp), &entries)
            .expect("save pack");
        let loaded = cache
            .load_pack(key, std::slice::from_ref(&stamp))
            .expect("round-trip load must succeed");
        assert_eq!(loaded, entries);

        // 1. Corrupting a payload byte triggers FNV-1a checksum rejection cleanly.
        let orig_bytes = std::fs::read(&pack_path).unwrap();
        let mut flipped = orig_bytes.clone();
        let last_idx = flipped.len() - 1;
        flipped[last_idx] ^= 0x01;
        std::fs::write(&pack_path, &flipped).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_none());

        // 2. Truncated pack file recovers cleanly as a cache miss.
        std::fs::write(&pack_path, &orig_bytes[..20]).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_none());

        // 3. Restore valid pack, then mutate source file size -> manifest check invalidates it.
        std::fs::write(&pack_path, &orig_bytes).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_some());
        std::fs::write(&src_file, b"synthetic-tfc-v2-resized-bytes").unwrap();
        assert!(!stamp.matches_disk());
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_none());
        let new_stamp = SourceFileStamp::from_path(&src_file).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&new_stamp)).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parallel_arena_packers_match_sequential_mesh_and_vertex_light_bytes() {
        // Build 16 synthetic meshes (> parallel threshold) and verify arena slices match
        // `MeshData::vertex_bytes()` and `MeshData::index_bytes()` byte-for-byte.
        let mut meshes = Vec::with_capacity(16);
        let mut v_lens = Vec::with_capacity(16);
        let mut i_lens = Vec::with_capacity(16);
        for m_idx in 0..16u32 {
            let mut verts = Vec::with_capacity(120);
            for v_idx in 0..120u32 {
                let f = (m_idx * 1000 + v_idx) as f32;
                verts.push(Vertex {
                    position: [f, f + 1.0, f + 2.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [f * 0.01, f * 0.02],
                    lightmap_uv: [0.25, 0.75],
                });
            }
            let indices: Vec<u32> = (0..120).collect();
            let mesh = MeshData {
                path: format!("Mesh_{m_idx}"),
                vertices: verts,
                indices,
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 120,
                }],
                lightmap_uvs: true,
            };
            v_lens.push(mesh.vertices.len() * VERTEX_BYTES);
            i_lens.push(mesh.indices.len() * 4);
            meshes.push(mesh);
        }

        let (v_chunks, v_slices) = plan_arena_chunks(&v_lens, MESH_ARENA_CHUNK_BYTES);
        assert_eq!(v_chunks.len(), 1);
        let v_arena = pack_arena_chunk_parallel(&v_chunks[0], |idx, dst| {
            pack_mesh_vertices_into(&meshes[idx], dst);
        });
        let (i_chunks, i_slices) = plan_arena_chunks(&i_lens, MESH_ARENA_CHUNK_BYTES);
        assert_eq!(i_chunks.len(), 1);
        let i_arena = pack_arena_chunk_parallel(&i_chunks[0], |idx, dst| {
            pack_mesh_indices_into(&meshes[idx], dst);
        });

        for (idx, mesh) in meshes.iter().enumerate() {
            let vs = &v_slices[idx];
            assert_eq!(vs.range.start % ARENA_SLICE_ALIGN, 0);
            assert_eq!(
                &v_arena[vs.range.start as usize..vs.range.end as usize],
                mesh.vertex_bytes().as_slice()
            );
            let is = &i_slices[idx];
            assert_eq!(is.range.start % ARENA_SLICE_ALIGN, 0);
            assert_eq!(
                &i_arena[is.range.start as usize..is.range.end as usize],
                mesh.index_bytes().as_slice()
            );
        }

        // Verify per-vertex light arena packing matches `pack_vertex_light_stream` byte-for-byte.
        let mut light_samples: Vec<Option<Vec<[u8; 8]>>> = Vec::new();
        let mut light_overrides: Vec<Option<Vec<[u8; 4]>>> = Vec::new();
        let mut vl_lens = Vec::new();
        for l_idx in 0..16u8 {
            let samples: Vec<[u8; 8]> = (0..300)
                .map(|k| [l_idx, (k & 255) as u8, 10, 255, 20, 30, 40, 255])
                .collect();
            let ov: Option<Vec<[u8; 4]>> = if l_idx % 2 == 0 {
                Some((0..300).map(|k| [(k & 255) as u8, 128, 64, 255]).collect())
            } else {
                None
            };
            vl_lens.push(300 * (VERTEX_LIGHT_BYTES as usize));
            light_samples.push(Some(samples));
            light_overrides.push(ov);
        }
        let (vl_chunks, vl_slices) = plan_arena_chunks(&vl_lens, MESH_ARENA_CHUNK_BYTES);
        let vl_arena = pack_arena_chunk_parallel(&vl_chunks[0], |idx, dst| {
            pack_vertex_light_stream_into(
                light_samples[idx].as_deref(),
                light_overrides[idx].as_deref(),
                dst,
            );
        });
        for idx in 0..16 {
            let sl = &vl_slices[idx];
            let expected = pack_vertex_light_stream(
                light_samples[idx].as_deref(),
                light_overrides[idx].as_deref(),
            )
            .unwrap();
            assert_eq!(
                &vl_arena[sl.range.start as usize..sl.range.end as usize],
                expected.as_slice()
            );
        }
    }

    #[test]
    fn shared_device_shader_and_warm_texture_cache_reuse_across_renderers() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let mesh = unit_tri_mesh(20.0);
        let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let instances = vec![Instance::new(&affine)];
        let bounds = instances_world_bounds(mesh.local_bounds(), &instances);
        let plan = DrawPlan {
            meshes: vec![mesh],
            slots: vec![MaterialSlot {
                path: "Mats.CacheProbe".into(),
                diffuse: vec![crate::draw::DiffuseCandidate {
                    path: "Tex.CacheProbe".into(),
                    priority: 100,
                    stub: false,
                }],
                constant: None,
                blend: Blend::Opaque,
                unlit: false,
                clip: crate::material::DEFAULT_CLIP,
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
            }],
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

        let seq = TEX_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ow_renderer_cache_test_{}_{}",
            std::process::id(),
            seq
        ));
        let src_file = root.join("Mock.tfc");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&src_file, b"mock-tfc").unwrap();
        let stamp = SourceFileStamp::from_path(&src_file).unwrap();
        let cache = GpuTextureDiskCache::at_dir(root.join("tex_v1"));

        // Seed a synthetic RGBA8 texture in a minimal UPK for the cold launch decoder callback.
        let make_tex = || -> Result<GpuTexture, String> {
            use ow_package::package::Package;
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
            payload.extend(words(&[1, 0, 16, 16, 0]));
            for _ in 0..4 {
                payload.extend_from_slice(&[20, 200, 40, 255]);
            }
            payload.extend(words(&[2, 2]));
            b.add_export(class, "TexCacheProbe", payload);
            let pkg = Package::from_decoded(Default::default(), "cache_probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &pkg, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."),
            )
            .map(GpuTexture::Rgba)
            .map_err(|e| e.to_string())
        };

        let device_cache = DeviceRenderCache::new(&device, &queue);
        assert_eq!(device_cache.shader_module_compiles(), 1, "DeviceRenderCache compiles WGSL ShaderModule once");
        assert_eq!(device_cache.render_pipeline_compiles(), 0);
        let mut cold_decodes = 0usize;
        let mut cold_src = |_path: &str| {
            cold_decodes += 1;
            make_tex()
        };
        let mut r1 = SceneRenderer::new_with_gpu_textures_with_cache(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut cold_src,
            &cache,
            std::slice::from_ref(&stamp),
            Some(&device_cache),
        )
        .expect("cold renderer");
        assert_eq!(cold_decodes, 1);
        let pipes_after_cold = device_cache.render_pipeline_compiles();
        assert_eq!(device_cache.shader_module_compiles(), 1, "first SceneRenderer compiles WGSL ShaderModule once");
        assert!(pipes_after_cold > 0, "first SceneRenderer compiles needed pipelines");

        // Warm launch on the SAME device + disk cache: 0 additional shader compiles, 0 additional
        // pipeline compiles, 0 texture decoder callbacks, shared GPU resources, and bit-identical output!
        let mut warm_decodes = 0usize;
        let mut warm_src = |_path: &str| -> Result<GpuTexture, String> {
            warm_decodes += 1;
            Err("warm cache must skip decoder callback".into())
        };
        let mut r2 = SceneRenderer::new_with_gpu_textures_with_cache(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut warm_src,
            &cache,
            std::slice::from_ref(&stamp),
            Some(&device_cache),
        )
        .expect("warm renderer");
        assert_eq!(warm_decodes, 0, "warm disk cache must skip texture decoding completely");
        assert!(
            Arc::ptr_eq(&r1.shared_resources, &device_cache.0)
                && Arc::ptr_eq(&r2.shared_resources, &device_cache.0),
            "both SceneRenderers must bind the exact same DeviceRenderCache instance"
        );
        assert!(
            !r2.pipelines.is_empty() && r1.pipelines.len() == r2.pipelines.len(),
            "second SceneRenderer must populate all scene pipelines from DeviceRenderCache"
        );
        assert!(
            !r2.depth_prepass_pipelines.is_empty()
                && r1.depth_prepass_pipelines.len() == r2.depth_prepass_pipelines.len(),
            "second SceneRenderer must populate all depth-prepass pipelines from DeviceRenderCache"
        );
        assert_eq!(device_cache.shader_module_compiles(), 1, "second SceneRenderer reuses compiled ShaderModule");
        assert_eq!(device_cache.render_pipeline_compiles(), pipes_after_cold, "second SceneRenderer reuses compiled RenderPipelines");

        let camera = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(32, 32).unwrap();
        let img1 = r1.capture(&device, &queue, (32, 32), &vp, camera.position).unwrap();
        let img2 = r2.capture(&device, &queue, (32, 32), &vp, camera.position).unwrap();
        assert_eq!(img1, img2, "warm cached renderer must render bit-identically to cold upload");
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_texture_batch_packs_bc1_bc3_rgba_alignment_luma_alpha_and_fallback_decode() {
        // 1. Native BC1 8x8 + 4x4 + 2x2 chain: verifies 256-byte row alignment, 512-byte mip offset
        //    alignment, physical block copy extents, and selective alpha-check gating.
        let bc1_tex = CachedGpuTexture {
            format: CachedTextureFormat::Bc1,
            mips: vec![
                CachedTextureMip {
                    width: 8,
                    height: 8,
                    // 4 blocks * 8 bytes; c0 > c1 (0xFFFF > 0x0000) => opaque BC1 blocks.
                    data: [0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00].repeat(4),
                },
                CachedTextureMip {
                    width: 4,
                    height: 4,
                    data: vec![0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                },
                CachedTextureMip {
                    width: 2,
                    height: 2,
                    data: vec![0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                },
            ],
            opaque: None,
        };
        let staged_bc1 = stage_one_texture(
            PendingTextureUpload {
                tex_id: 7,
                tex: bc1_tex.clone(),
                srgb: true,
                luma_as_alpha: false,
                need_alpha_check: true,
            },
            true,
        )
        .expect("BC1 staging");
        assert_eq!(staged_bc1.tex_id, 7);
        assert_eq!(staged_bc1.format, wgpu::TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(staged_bc1.mip_level_count, 3);
        assert_eq!(staged_bc1.raw_upload_bytes, 32 + 8 + 8);
        assert!(staged_bc1.opaque, "c0 > c1 BC1 blocks must report opaque when checked");
        for mc in &staged_bc1.mip_copies {
            assert_eq!(mc.rel_offset % STAGING_OFFSET_ALIGN, 0);
            assert_eq!(mc.bytes_per_row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
            assert_eq!(mc.copy_width % 4, 0);
            assert_eq!(mc.copy_height % 4, 0);
        }
        assert_eq!(staged_bc1.mip_copies[2].copy_width, 4);
        assert_eq!(staged_bc1.mip_copies[2].copy_height, 4);

        // Skipping alpha check on non-translucent textures keeps opaque = false without scanning.
        let staged_bc1_unchecked = stage_one_texture(
            PendingTextureUpload {
                tex_id: 8,
                tex: bc1_tex.clone(),
                srgb: false,
                luma_as_alpha: false,
                need_alpha_check: false,
            },
            true,
        )
        .expect("unchecked BC1 staging");
        assert_eq!(staged_bc1_unchecked.format, wgpu::TextureFormat::Bc1RgbaUnorm);
        assert!(!staged_bc1_unchecked.opaque);

        // 2. Non-BC fallback decodes BC1 cleanly to RGBA8 with 256-byte row alignment.
        let staged_fallback = stage_one_texture(
            PendingTextureUpload {
                tex_id: 9,
                tex: bc1_tex,
                srgb: true,
                luma_as_alpha: false,
                need_alpha_check: true,
            },
            false,
        )
        .expect("BC1->RGBA8 fallback staging");
        assert_eq!(staged_fallback.format, wgpu::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(staged_fallback.raw_upload_bytes, (8 * 8 + 4 * 4 + 2 * 2) * 4);
        assert!(staged_fallback.opaque);

        // 3. `luma_as_alpha` transforms RGB peak * 0.65 into white-tinted alpha and forces opaque = false.
        let staged_luma = stage_one_texture(
            PendingTextureUpload {
                tex_id: 10,
                tex: CachedGpuTexture {
                    format: CachedTextureFormat::Rgba8,
                    mips: vec![CachedTextureMip {
                        width: 2,
                        height: 1,
                        data: vec![100, 200, 50, 255, 0, 0, 0, 255],
                    }],
                    opaque: Some(true),
                },
                srgb: true,
                luma_as_alpha: true,
                need_alpha_check: true,
            },
            true,
        )
        .expect("luma_as_alpha staging");
        assert!(!staged_luma.opaque);
        assert_eq!(&staged_luma.staged_bytes[0..8], &[255, 255, 255, 130, 255, 255, 255, 0]);

        // 4. Malformed mip dimensions / byte counts return None cleanly without panicking.
        let bad_bc = CachedGpuTexture {
            format: CachedTextureFormat::Bc3,
            mips: vec![CachedTextureMip {
                width: 4,
                height: 4,
                data: vec![0u8; 4], // expected 16 bytes
            }],
            opaque: None,
        };
        assert!(
            stage_one_texture(
                PendingTextureUpload {
                    tex_id: 11,
                    tex: bad_bc,
                    srgb: true,
                    luma_as_alpha: false,
                    need_alpha_check: false,
                },
                true,
            )
            .is_none()
        );
        let bad_rgba = CachedGpuTexture {
            format: CachedTextureFormat::Rgba8,
            mips: vec![CachedTextureMip {
                width: 4,
                height: 4,
                data: vec![0u8; 12], // expected 64 bytes
            }],
            opaque: None,
        };
        assert!(
            stage_one_texture(
                PendingTextureUpload {
                    tex_id: 12,
                    tex: bad_rgba,
                    srgb: true,
                    luma_as_alpha: false,
                    need_alpha_check: false,
                },
                true,
            )
            .is_none()
        );

        // 5. `plan_pack_key` is deterministic and reflects texture path changes.
        let plan_a = DrawPlan {
            meshes: Vec::new(),
            slots: vec![MaterialSlot {
                path: "Mats.A".into(),
                diffuse: vec![crate::draw::DiffuseCandidate {
                    path: "Tex.A".into(),
                    priority: 100,
                    stub: false,
                }],
                constant: None,
                blend: Blend::Opaque,
                unlit: false,
                clip: crate::material::DEFAULT_CLIP,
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
            }],
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let key_a1 = GpuTextureDiskCache::plan_pack_key(&plan_a);
        let key_a2 = GpuTextureDiskCache::plan_pack_key(&plan_a);
        assert_eq!(key_a1, key_a2);
        let mut plan_b = plan_a;
        plan_b.slots[0].diffuse[0].path = "Tex.B".into();
        assert_ne!(key_a1, GpuTextureDiskCache::plan_pack_key(&plan_b));

        // 6. Evicting an unknown session ID is a safe no-op.
        evict_device_resource_cache(u64::MAX);
    }

    #[test]
    fn w7_1_directional_shadow_map_casts_shadow_and_zero_strength_restores_lit_luma_gpu() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Build a large horizontal receiver quad on Z=0 and a smaller opaque occluder directly
        // above its center at Z=180 while the sun shines straight down from +Z.
        let make_quad = |half_x: f32, half_y: f32, z: f32, name: &str| -> MeshData {
            let verts = vec![
                Vertex { position: [-half_x, -half_y, z], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [half_x, -half_y, z], normal: [0.0, 0.0, 1.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [half_x, half_y, z], normal: [0.0, 0.0, 1.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [-half_x, half_y, z], normal: [0.0, 0.0, 1.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ];
            MeshData {
                path: name.into(),
                vertices: verts,
                indices: vec![0, 3, 2, 0, 2, 1],
                sections: vec![SectionRange { first_index: 0, index_count: 6 }],
                lightmap_uvs: false,
            }
        };
        let floor_mesh = make_quad(600.0, 600.0, 0.0, "SynthShadowFloor");
        let occluder_mesh = make_quad(120.0, 120.0, 220.0, "SynthShadowRoof");
        let floor_aff = Placement::new([400.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let roof_aff = Placement::new([400.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let floor_insts = vec![Instance::new(&floor_aff)];
        let roof_insts = vec![Instance::new(&roof_aff)];
        let floor_bounds = instances_world_bounds(floor_mesh.local_bounds(), &floor_insts);
        let roof_bounds = instances_world_bounds(occluder_mesh.local_bounds(), &roof_insts);

        let plan = DrawPlan {
            meshes: vec![floor_mesh, occluder_mesh],
            slots: vec![constant_slot("Mats.GreyWall", [0.45, 0.45, 0.45], Blend::Opaque)],
            lightings: Vec::new(),
            batches: vec![
                Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: floor_insts,
                    bounds: floor_bounds,
                },
                Batch {
                    key: BatchKey {
                        mesh: 1,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: roof_insts,
                    bounds: roof_bounds,
                },
            ],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };

        let lighting = Lighting {
            sun_direction: [0.05, 0.0, 0.998],
            sun: [1.0, 0.96, 0.88],
            sky_upper: [0.16, 0.20, 0.28],
            sky_lower: [0.10, 0.12, 0.16],
            exposure: 0.9,
            fog: FogParams::disabled(),
        };
        let mut src = |_: &str| Err("constant slots".into());
        let mut renderer = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            lighting,
            &mut src,
        )
        .expect("shadow test renderer");
        renderer.set_ink_outlines(false);
        renderer.set_hdr_post_process(false);

        // Camera looks down at the floor center (under the roof) and its sunlit right side,
        // positioned below the roof height so the roof casts a shadow onto the floor without
        // blocking the camera's line of sight to the floor.
        let cam = FlyCamera::at([40.0, 0.0, 120.0], Rotator::new(-3_277, 0, 0));
        let vp = cam.view_projection(96, 64).unwrap();
        let luma_at = |rgba: &[u8], x: usize, y: usize| -> f32 {
            let p = &rgba[(y * 96 + x) * 4..];
            0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
        };

        // 1. Default directional shadow strength: center under occluder must be measurably darker
        //    than the sunlit floor outside the occluder footprint.
        let img_shadowed = renderer
            .capture(&device, &queue, (96, 64), &vp, cam.position)
            .unwrap();
        let center_shadow_luma = luma_at(&img_shadowed, 48, 32);
        let side_lit_luma = luma_at(&img_shadowed, 88, 32);
        assert!(
            side_lit_luma > center_shadow_luma + 25.0,
            "directional shadow map must cast a measurable shadow: lit={side_lit_luma:?} shadowed={center_shadow_luma:?}"
        );

        // 2. LiveRenderOverrides shadow_strength = 0.0 cleanly disables shadowing and restores full
        //    unshadowed luminance at the occluded center.
        renderer.set_live_render_overrides(LiveRenderOverrides {
            shadow_strength: Some(0.0),
            ..Default::default()
        });
        let img_unshadowed = renderer
            .capture(&device, &queue, (96, 64), &vp, cam.position)
            .unwrap();
        let center_unshadowed_luma = luma_at(&img_unshadowed, 48, 32);
        assert!(
            center_unshadowed_luma > center_shadow_luma + 25.0,
            "shadow_strength=0.0 must restore full unshadowed luma: unshadowed={center_unshadowed_luma:?} shadowed={center_shadow_luma:?}"
        );
        assert!(
            (center_unshadowed_luma - side_lit_luma).abs() < 12.0,
            "unshadowed center must match lit side luma: center={center_unshadowed_luma:?} side={side_lit_luma:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w7_1_sky_aurora_starfield_sun_glare_and_shader_hot_reload_gpu() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |w: u32, h: u32, bgra_bytes: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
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
            let mip_bytes = w * h * 4;
            payload.extend(words(&[1, 0, mip_bytes, mip_bytes, 0]));
            payload.extend_from_slice(bgra_bytes);
            payload.extend(words(&[w, h]));
            b.add_export(class, "SkyProbeTex", payload);
            let pkg = Package::from_decoded(Default::default(), "sky_probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&pkg, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            let mut px = Vec::with_capacity(4 * 4 * 4);
            for _ in 0..16 {
                px.extend_from_slice(&bgra);
            }
            build_rgba_tex(4, 4, &px)
        };

        // Large sky backdrop quad spanning the upper hemisphere ahead of the camera.
        let sky_mesh = MeshData {
            path: "SynthAuroraSky".into(),
            vertices: vec![
                Vertex { position: [500.0, -900.0, -50.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.8], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [500.0, 900.0, -50.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.8], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [500.0, 900.0, 750.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [500.0, -900.0, 750.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let mut sky_slot = constant_slot("Mats.SynthAuroraSky", [1.0, 1.0, 1.0], Blend::Opaque);
        sky_slot.unlit = true;
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.SkyStrip".into(),
            clouds: "Tex.Clouds".into(),
            time_of_day: 64.0,
            sky_brightness: 1.0,
            cloud_brightness: 1.0,
            cloud_cap_opacity: 0.4,
        });
        let sky_aff = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let sky_insts = vec![Instance::new(&sky_aff)];
        let sky_bounds = instances_world_bounds(sky_mesh.local_bounds(), &sky_insts);
        let sky_plan = DrawPlan {
            meshes: vec![sky_mesh],
            slots: vec![sky_slot],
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
                instances: sky_insts,
                bounds: sky_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };

        let mut tw_fog = FogParams::disabled();
        tw_fog.lightmap_tint = Some([0.42, 0.62, 1.0]);
        tw_fog.sky_twilight_weight = 0.85;
        let base_lighting = Lighting {
            sun_direction: [0.92, 0.0, 0.39],
            sun: [1.0, 0.98, 0.96],
            sky_upper: [0.10, 0.22, 0.55],
            sky_lower: [0.08, 0.12, 0.25],
            exposure: 1.0,
            fog: tw_fog,
        };
        let mut src = |p: &str| {
            if p == "Tex.SkyStrip" {
                solid_tex([90, 42, 18, 255]) // deep cobalt sky
            } else {
                solid_tex([0, 0, 0, 255]) // clear sky (no cloud occlusion)
            }
        };
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &sky_plan,
            base_lighting,
            &mut src,
        )
        .expect("aurora sky renderer");
        r.set_ink_outlines(false);
        r.set_hdr_post_process(false);

        let cam = FlyCamera::at([0.0; 3], Rotator::new(4_096, 0, 0));
        let vp = cam.view_projection(96, 64).unwrap();

        // 1. Baseline twilight sky (aurora = 0, stars = 0) vs active aurora + starfield.
        let img_base = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        r.set_live_render_overrides(LiveRenderOverrides {
            aurora_intensity: Some(1.0),
            star_visibility: Some(1.0),
            ..Default::default()
        });
        let img_aurora = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        let mut emerald_lift_pixels = 0usize;
        let mut star_spark_pixels = 0usize;
        for (a, b) in img_aurora.chunks_exact(4).zip(img_base.chunks_exact(4)) {
            if a[1] > b[1].saturating_add(25) && a[1] > a[0].saturating_add(15) {
                emerald_lift_pixels += 1;
            }
            if a[0] > b[0].saturating_add(35) && a[1] > b[1].saturating_add(35) {
                star_spark_pixels += 1;
            }
        }
        assert!(
            emerald_lift_pixels >= 40,
            "aurora_intensity=1.0 must render sweeping emerald-cyan aurora pixels, got {emerald_lift_pixels}"
        );
        assert!(
            star_spark_pixels >= 4,
            "star_visibility=1.0 must render pinpoint upper-sky stars, got {star_spark_pixels}"
        );

        // 2. Daytime sunlit_horizon_glow > 0 produces bright additive sun glare toward sun_direction.
        let mut day_lit = base_lighting;
        day_lit.fog = FogParams::disabled();
        day_lit.fog.sunlit_horizon_glow = 0.0;
        r.set_live_render_overrides(LiveRenderOverrides::default());
        r.set_lighting(day_lit);
        let img_day_low_glow = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        day_lit.fog.sunlit_horizon_glow = 1.0;
        r.set_lighting(day_lit);
        let img_day_high_glow = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        let mean_luma = |rgba: &[u8]| -> f64 {
            let sum: f64 = rgba
                .chunks_exact(4)
                .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
                .sum();
            sum / ((rgba.len() / 4) as f64)
        };
        assert!(
            mean_luma(&img_day_high_glow) > mean_luma(&img_day_low_glow) + 10.0,
            "sunlit_horizon_glow=1.0 must add bright daytime sun glare: high={:?} low={:?}",
            mean_luma(&img_day_high_glow),
            mean_luma(&img_day_low_glow)
        );

        // 3. reload_scene_shader_wgsl succeeds on valid WGSL and cleanly returns Err while keeping
        //    existing working pipelines intact on broken WGSL (zero panics, zero uncaptured errors).
        let before_reload = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        let bad_res = r.reload_scene_shader_wgsl(&device, "fn broken_wgsl( { !!!");
        assert!(bad_res.is_err(), "broken WGSL must return Err");
        let after_bad = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        assert_eq!(
            before_reload, after_bad,
            "failed shader hot-reload must keep previous pipelines rendering identically"
        );

        let valid_res =
            r.reload_scene_shader_wgsl(&device, SceneRenderer::default_scene_shader_wgsl());
        assert!(valid_res.is_ok(), "valid WGSL hot-reload failed: {valid_res:?}");
        let after_good = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        assert_eq!(before_reload, after_good);
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w8_3_exact_height_fog_sharp_ceiling_extinction_inv_ln2_and_disabled_skip() {
        use crate::lighting::{HeightFog, SceneLights};

        // 1. Disabled (kismet_activated) persistent fog is skipped by exact BL2 evaluation;
        //    only bEnabled=true layer contributes raw density, sharp ceiling, ExtinctionDistance->T=0, 1/ln(2).
        let mut lights = SceneLights::default();
        lights.height_fogs = vec![
            HeightFog {
                path: "DisabledPersistentFog".into(),
                level: "Syn_P".into(),
                height: 2_000.0,
                color: [0.05, 0.20, 0.90],
                brightness: 1.0,
                density: 0.000_3,
                start_distance: 0.0,
                extinction_distance: 100_000.0,
                is_exponential: false,
                height_falloff: None,
                max_opacity: None,
                kismet_activated: true,
            },
            HeightFog {
                path: "ActiveSublevelFog".into(),
                level: "Syn_Light".into(),
                height: 5_000.0,
                color: [0.20, 0.40, 0.80],
                brightness: 2.0,
                density: 2.0e-5,
                start_distance: 2_000.0,
                extinction_distance: 10_000.0,
                is_exponential: false,
                height_falloff: None,
                max_opacity: None,
                kismet_activated: false,
            },
        ];
        lights.height_fog = Some(lights.height_fogs[0].clone());
        let fog = FogParams::from_scene(&lights, 1.0);

        // Below StartDistance (2000 uu) -> zero fog (disabled 0.0003 layer at start=0 is skipped!).
        let (t_near, insc_near) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, 1_500.0);
        assert_eq!(t_near, 1.0);
        assert_eq!(insc_near, [0.0; 3]);

        // Sharp ceiling: 1 uu above Height=5000 -> T == 1.0 (zero 900 uu taper!).
        let (t_above, insc_above) = fog.eval_height_fog_transmittance_and_inscatter(5_001.0, 5_001.0, 8_000.0);
        assert_eq!(t_above, 1.0, "exact HeightFog ceiling must be sharp above Height");
        assert_eq!(insc_above, [0.0; 3]);

        // Inside slab below ExtinctionDistance: exact T = (1 - 2e-5)^3000 and inscatter = (1/ln2)*(1-T)*color*brightness.
        let (t_mid, insc_mid) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, 5_000.0);
        let want_t = ow_core::num::pow_f64(1.0_f64 - 2.0e-5, 3_000.0) as f32;
        assert!((t_mid - want_t).abs() < 1e-4, "t_mid={t_mid} want={want_t}");
        let want_r = HEIGHT_FOG_INV_LN2 * (1.0 - want_t) * 0.40;
        assert!((insc_mid[0] - want_r).abs() < 1e-4, "inscatter R={:?} want={want_r}", insc_mid[0]);

        // ExtinctionDistance forces exact T == 0.0 (100% opaque fog) when path >= 10,000 uu.
        let (t_ext, insc_ext) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, 15_000.0);
        assert_eq!(t_ext, 0.0, "ExtinctionDistance must force T == 0.0");
        assert!((insc_ext[2] - HEIGHT_FOG_INV_LN2 * 1.60).abs() < 1e-3, "insc_ext={insc_ext:?}");
    }

    #[test]
    fn w8_3_tod_lightmap_debug_pass_modes_prefog_ink_and_sky_gpu() {
        use crate::draw::{DiffuseCandidate, InstanceLight, LightMode, LightingSlot, ShadowMode};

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let pkg = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&pkg, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| build_rgba_tex(4, 4, &bgra.repeat(16));
        let mk_quad = |name: &str, half_y: f32, half_z: f32| -> MeshData {
            let v = [
                ([0.0, -half_y, -half_z], [0.0, 0.0]),
                ([0.0, half_y, -half_z], [1.0, 0.0]),
                ([0.0, half_y, half_z], [1.0, 1.0]),
                ([0.0, -half_y, half_z], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex { position, normal: [-1.0, 0.0, 0.0], uv, lightmap_uv: uv })
            .to_vec();
            MeshData {
                path: name.into(),
                vertices: v,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange { first_index: 0, index_count: 6 }],
                lightmap_uvs: true,
            }
        };

        // 1. D_tod accurately scales LM1 dominant bounce while leaving LM0 invariant.
        let quad = mk_quad("Synth.TodQuad", 120.0, 120.0);
        let mut mat = constant_slot("Synth.TodMat", [1.0, 1.0, 1.0], Blend::Opaque);
        mat.constant = None;
        mat.diffuse = vec![DiffuseCandidate { path: "Tex.White".into(), priority: 100, stub: false }];
        let aff = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let mut inst = Instance::new(&aff);
        inst.light = InstanceLight {
            mode: LightMode::Texture,
            lightmap_rect: [1.0, 1.0, 0.0, 0.0],
            scales: [[0.2, 0.2, 0.2], [0.5, 0.5, 0.5]],
            shadow: ShadowMode::None,
            ..Default::default()
        };
        let bounds = instances_world_bounds(quad.local_bounds(), std::slice::from_ref(&inst));
        let lm_plan = DrawPlan {
            meshes: vec![quad.clone()],
            slots: vec![mat.clone()],
            lightings: vec![LightingSlot {
                textures: [Some("Tex.Lm0".into()), Some("Tex.Lm1".into())],
                shadow: None,
                samples: None,
                override_colors: None,
                shadow_1d: None,
            }],
            batches: vec![Batch {
                key: BatchKey { mesh: 0, section: 0, material: Some(0), lighting: Some(0), two_sided: true, mirrored: false },
                instances: vec![inst],
                bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut lm_src = |p: &str| match p {
            "Tex.Lm0" => solid_tex([128, 128, 128, 255]),
            "Tex.Lm1" => solid_tex([200, 200, 200, 255]),
            _ => solid_tex([255, 255, 255, 255]),
        };
        let mut base_l = Lighting { sun_direction: [-1.0, 0.0, 0.0], sun: [0.0; 3], sky_upper: [0.0; 3], sky_lower: [0.0; 3], exposure: 1.0, fog: FogParams::disabled() };
        base_l.fog.lightmap_tint = Some([0.2, 0.2, 1.0]);
        let mut r_lm = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, &lm_plan, base_l, &mut lm_src).unwrap();
        r_lm.set_ink_outlines(false);
        r_lm.set_hdr_post_process(false);
        let cam = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = cam.view_projection(48, 48).unwrap();
        let px_blue = r_lm.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let c_blue = &px_blue[(24 * 48 + 24) * 4..][..4];
        base_l.fog.lightmap_tint = Some([1.0, 0.2, 0.2]);
        r_lm.set_lighting(base_l);
        let px_red = r_lm.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let c_red = &px_red[(24 * 48 + 24) * 4..][..4];
        assert!(c_blue[2] > c_blue[0] + 40 && c_red[0] > c_red[2] + 40, "D_tod must steer LM1 chroma: blue={c_blue:?} red={c_red:?}");

        // 2. Pre-fog EdgeApply: foreground silhouette hits jet-black (<=2/255) while distant silhouette
        //    inside active HeightFog dissolves into fog inscattering + DebugPassMode isolates every pass!
        let near_quad = mk_quad("Synth.NearBox", 55.0, 60.0);
        let far_quad = mk_quad("Synth.FarBox", 900.0, 900.0);
        let back_quad = mk_quad("Synth.BackWall", 4000.0, 4000.0);
        // In UE3 left-handed Z-up (+X forward, +Y right, +Z up), y < 0 projects to left half (x < 64)
        // and y > 0 projects to right half (x >= 64).
        let a_near = Placement::new([250.0, -75.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let a_far = Placement::new([5_500.0, 1_100.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let a_back = Placement::new([12_000.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let mk_b = |mesh_idx: u32, m: &MeshData, aff: crate::frame::Affine| {
            let inst = Instance::new(&aff);
            let b = instances_world_bounds(m.local_bounds(), std::slice::from_ref(&inst));
            Batch {
                key: BatchKey { mesh: mesh_idx, section: 0, material: Some(0), lighting: None, two_sided: true, mirrored: false },
                instances: vec![inst],
                bounds: b,
            }
        };
        let scene_plan = DrawPlan {
            meshes: vec![near_quad.clone(), far_quad.clone(), back_quad.clone()],
            slots: vec![mat],
            lightings: Vec::new(),
            batches: vec![mk_b(0, &near_quad, a_near), mk_b(1, &far_quad, a_far), mk_b(2, &back_quad, a_back)],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut scene_fog = FogParams::disabled();
        scene_fog.color = [0.20, 0.45, 0.85];
        scene_fog.start = 1_000.0;
        scene_fog.density = 3.0e-4;
        scene_fog.height = 5_000.0;
        scene_fog.max_opacity = 1.0;
        scene_fog.is_slab = true;
        scene_fog.extinction_distance = 100_000.0;
        let scene_lgt = Lighting {
            sun_direction: [-0.85, 0.15, 0.50],
            sun: [0.85, 0.85, 0.85],
            sky_upper: [0.25, 0.25, 0.25],
            sky_lower: [0.20, 0.20, 0.20],
            exposure: 1.0,
            fog: scene_fog,
        };
        let mut white_src = |_: &str| solid_tex([220, 220, 220, 255]);
        let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, &scene_plan, scene_lgt, &mut white_src).unwrap();
        let vp_scene = cam.view_projection(128, 96).unwrap();

        assert_eq!(r.debug_pass_mode(), DebugPassMode::Final);
        let img_final = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoOutline);
        let img_no_outline = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoPost);
        let img_no_post = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoFogNoPost);
        let img_no_fog = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoDShadowNoFogNoPost);
        let img_no_dshadow = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();

        let mean_abs_diff = |a: &[u8], b: &[u8]| -> f64 {
            let mut sum = 0u64;
            for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
                sum += u64::from(pa[0].abs_diff(pb[0])) + u64::from(pa[1].abs_diff(pb[1])) + u64::from(pa[2].abs_diff(pb[2]));
            }
            (sum as f64) / ((a.len() / 4 * 3) as f64)
        };
        assert!(mean_abs_diff(&img_final, &img_no_outline) > 0.5, "NoOutline must remove comic ink");
        assert!(mean_abs_diff(&img_final, &img_no_post) > 1.0, "NoPost must bypass UberPostProcess");
        assert!(mean_abs_diff(&img_no_post, &img_no_fog) > 5.0, "NoFogNoPost must remove fullscreen HeightFog");
        assert!(mean_abs_diff(&img_no_fog, &img_no_dshadow) >= 0.0, "NoDShadowNoFogNoPost renders cleanly");

        // Foreground silhouette (left half of Final frame, x < 64) reaches pure jet-black ink (<= 2/255),
        // and post-fog EdgeApply (P0-D5: WillowScenePostProcess order) keeps distant silhouette ink
        // dark (#000000-ish, not washed out into pale blue fog inscattering)!
        let mut fg_min_luma = 255u8;
        let mut far_min_b = 255u8;
        let mut far_ink_pixels = 0usize;
        for py in 12..84usize {
            for px in 4..60usize {
                let off = (py * 128 + px) * 4;
                fg_min_luma = fg_min_luma.min(img_final[off].max(img_final[off + 1]).max(img_final[off + 2]));
            }
            for px in 68..124usize {
                let off = (py * 128 + px) * 4;
                if img_no_outline[off + 2].saturating_sub(img_final[off + 2]) >= 4 {
                    far_ink_pixels += 1;
                    far_min_b = far_min_b.min(img_final[off + 2]);
                }
            }
        }
        assert!(fg_min_luma <= 2, "post-fog EdgeApply must hit pure jet-black foreground ink, got min={fg_min_luma}");
        assert!(far_ink_pixels > 0 && far_min_b <= 12, "post-fog distant ink must stay dark instead of washing into pale-blue fog: pixels={far_ink_pixels} min_b={far_min_b}");

        // P0-C1: verify steady-state encode bind-group caching (1 build on first frame at (128,96),
        // 0 rebuilds on repeated frames at the same size, and exactly +1 rebuild on resize).
        let rebuilds_before = r.encode_bind_group_rebuilds();
        let _ = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        let _ = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        assert_eq!(
            r.encode_bind_group_rebuilds(),
            rebuilds_before,
            "steady-state encode() at unchanged viewport size must perform zero bind-group rebuilds"
        );
        let vp_resized = cam.view_projection(160, 96).unwrap();
        let _ = r.capture(&device, &queue, (160, 96), &vp_resized, [0.0; 3]).unwrap();
        assert_eq!(
            r.encode_bind_group_rebuilds(),
            rebuilds_before + 1,
            "viewport resize must rebuild cached encode bind groups exactly once"
        );

        // 3. Exact Mat_SkyTimeOfDay_Master + Master_ArauraBorealis (`BorealisMesh`) render with 0 errors.
        let mut borealis_slot = constant_slot("Prop_Skybox.Materials.Master_ArauraBorealis", [1.0; 3], Blend::Additive);
        borealis_slot.constant = None;
        borealis_slot.unlit = true;
        borealis_slot.diffuse = vec![DiffuseCandidate { path: "Tex.AuroraMask".into(), priority: 100, stub: false }];
        let bor_b = material_bytes(Some(&borealis_slot), Pass::Additive, 0.0, [0.0; 3], false);
        let bor_flags = f32::from_le_bytes(bor_b[13 * 4..14 * 4].try_into().unwrap()) as u32;
        assert_ne!(bor_flags & MATERIAL_FLAG_BOREALIS_AURORA, 0, "Master_ArauraBorealis must set MATERIAL_FLAG_BOREALIS_AURORA");
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn phase1b_light_attenuation_resolve_shader_uniforms_and_pipeline_validate() {
        let eye = [10.0, 20.0, 30.0];
        let sun = [0.0, 0.0, 1.0];
        let full_size = (1280, 720);
        let small_size = (64, 64);
        let shadow_params = [1.0, DEFAULT_DIRECTIONAL_SHADOW_BIAS, 1.0 / 2048.0, 1.0];
        let bytes = light_attenuation_uniform_bytes(
            &Mat4::IDENTITY,
            &Mat4::IDENTITY,
            eye,
            sun,
            full_size,
            shadow_params,
        );
        assert_eq!(bytes.len(), LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
        let bad_eye = [f32::NAN, 0.0, 0.0];
        let bad_sun = [f32::INFINITY, 0.0, 0.0];
        let bad_params = [f32::NAN, f32::NEG_INFINITY, 0.0, 1.0];
        let mut bad_mat = Mat4::IDENTITY;
        bad_mat.cols[0][0] = f32::NAN;
        let nonfinite = light_attenuation_uniform_bytes(
            &bad_mat,
            &bad_mat,
            bad_eye,
            bad_sun,
            small_size,
            bad_params,
        );
        assert_eq!(nonfinite.len(), LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
        for chunk in nonfinite.chunks_exact(4) {
            let v = f32::from_le_bytes(chunk.try_into().unwrap());
            assert!(v.is_finite(), "non-finite inputs must sanitize cleanly");
        }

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _shared = SharedDeviceResources::create(&device, &queue);
        assert!(
            block_on(scope.pop()).is_none(),
            "SharedDeviceResources including light_attenuation_pipeline must validate with zero wgpu errors"
        );
    }

    #[test]
    fn p0_d1_upload_cube_texture_strict_face_and_mip_validation() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let supports_bc = adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let required_features = if supports_bc {
            wgpu::Features::TEXTURE_COMPRESSION_BC
        } else {
            wgpu::Features::empty()
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features,
            ..Default::default()
        })) else {
            return;
        };

        let make_rgba = |w: u32, h: u32| CachedGpuTexture {
            format: CachedTextureFormat::Rgba8,
            mips: vec![CachedTextureMip {
                width: w,
                height: h,
                data: vec![200u8; (w as usize) * (h as usize) * 4],
            }],
            opaque: Some(true),
        };
        let make_bc1 = |dims: &[(u32, u32)]| CachedGpuTexture {
            format: CachedTextureFormat::Bc1,
            mips: dims
                .iter()
                .map(|&(w, h)| CachedTextureMip {
                    width: w,
                    height: h,
                    data: vec![0u8; ((w as usize) / 4) * ((h as usize) / 4) * 8],
                })
                .collect(),
            opaque: Some(true),
        };

        // 1. Mismatched face dimensions must cleanly return None (no silent resampling).
        let mismatch_faces = vec![
            make_rgba(4, 4), make_rgba(4, 4), make_rgba(4, 4),
            make_rgba(4, 4), make_rgba(4, 4), make_rgba(8, 8),
        ];
        assert!(
            upload_cached_cube_texture(&device, &queue, &mismatch_faces, true, 64, supports_bc)
                .is_none(),
            "mismatched face dimensions must return None"
        );

        // 2. Non-square faces must cleanly return None (no silent resampling).
        let nonsquare_faces: Vec<_> = (0..6).map(|_| make_rgba(8, 4)).collect();
        assert!(
            upload_cached_cube_texture(&device, &queue, &nonsquare_faces, true, 64, supports_bc)
                .is_none(),
            "non-square cube faces must return None"
        );

        // 3. Mismatched face formats must cleanly return None.
        if supports_bc {
            let fmt_mismatch = vec![
                make_bc1(&[(8, 8)]), make_rgba(8, 8), make_rgba(8, 8),
                make_rgba(8, 8), make_rgba(8, 8), make_rgba(8, 8),
            ];
            assert!(
                upload_cached_cube_texture(&device, &queue, &fmt_mismatch, true, 64, true).is_none(),
                "mismatched face formats must return None"
            );
        }

        // 4. Valid uniform square RGBA8 faces upload cleanly.
        let ok_faces: Vec<_> = (0..6).map(|_| make_rgba(4, 4)).collect();
        assert!(
            upload_cached_cube_texture(&device, &queue, &ok_faces, true, 64, supports_bc).is_some(),
            "uniform square RGBA8 faces must upload"
        );

        // 5. BC1 cube with skipped mip level (16x16 -> 4x4, missing 8x8) must truncate usable_mips
        // to 1 and upload cleanly without wgpu mip-dimension validation failure.
        if supports_bc {
            let skipped_mip: Vec<_> = (0..6).map(|_| make_bc1(&[(16, 16), (4, 4)])).collect();
            assert!(
                upload_cached_cube_texture(&device, &queue, &skipped_mip, true, 64, true).is_some(),
                "BC1 cube with broken mip halving must truncate usable_mips and succeed cleanly"
            );
        }
    }

    #[test]
    fn a1_3_dynamic_actor_visibility_and_initially_hidden_gpu() {
        use crate::draw::{DynamicInstanceRef, Instance, MeshData, SectionRange, Vertex};
        use crate::frame::{Placement, perspective_reverse_z_infinite, view_matrix};
        use crate::material::Blend;
        use crate::scene::ExportKey;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Synthetic quad facing the camera at X = 200 uu (red solid material).
        let quad = MeshData {
            path: "Synth.ShovelQuad".into(),
            vertices: vec![
                Vertex { position: [0.0, -80.0, -80.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [0.0,  80.0, -80.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0,  80.0,  80.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [0.0, -80.0,  80.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let mut mat = constant_slot("Synth.ShovelMat", [1.0, 0.05, 0.05], Blend::Opaque);
        mat.unlit = true;

        let aff = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let authored_inst = Instance::new(&aff);
        // Simulate an actor-level `bHidden = true` InterpActor (zero-scaled in DrawPlan).
        let mut hidden_inst = authored_inst;
        hidden_inst.world = zero_scaled_world_at(&authored_inst.world);
        let key_shovel = ExportKey { level: 0, export: 30 };
        let key_snow = ExportKey { level: 0, export: 31 };

        let mut dyn_map = DetMap::new();
        dyn_map.insert(key_shovel, vec![DynamicInstanceRef { batch: 0, instance: 0 }]);
        dyn_map.insert(key_snow, vec![DynamicInstanceRef { batch: 0, instance: 1 }]);

        let plan = DrawPlan {
            meshes: vec![quad],
            slots: vec![mat],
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
                instances: vec![hidden_inst, authored_inst],
                bounds: None,
            }],
            dynamic_placements: dyn_map,
            stats: Default::default(),
        };
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut |_| Err("no textures".into()),
        )
        .expect("build SceneRenderer");
        r.set_ink_outlines(false);

        // Register `InterpActor_30` (initially_hidden = true, authored transform supplied) and
        // `SnowClump1` (initially_hidden = false).
        assert!(r.register_dynamic_actor_with_transform(
            "InterpActor_30",
            key_shovel,
            authored_inst.world.cols,
            true,
        ));
        assert!(r.register_dynamic_actor("SnowClump1", key_snow, false));
        assert!(!r.register_dynamic_actor(
            "MissingActor",
            ExportKey { level: 9, export: 999 },
            false
        ));
        assert_eq!(r.is_actor_initially_hidden("InterpActor_30"), Some(true));
        assert_eq!(r.is_actor_visible("InterpActor_30"), Some(false));
        assert_eq!(r.is_actor_initially_hidden("SnowClump1"), Some(false));
        assert_eq!(r.is_actor_visible("SnowClump1"), Some(true));
        assert!(!r.set_actor_visibility("Unknown_Actor_Path", true));

        let eye = [0.0, 0.0, 0.0];
        let view = view_matrix(eye, Rotator::default()).unwrap();
        let proj = perspective_reverse_z_infinite(60.0, 1.0, 10.0).unwrap();
        let vp = proj.mul(&view);
        let center_px = |ren: &mut SceneRenderer| -> [u8; 4] {
            let rgba = ren.capture(&device, &queue, (32, 32), &vp, eye).unwrap();
            let i = (16 * 32 + 16) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };

        // Initially: SnowClump1 is visible (bright red center pixel).
        let px_initial = center_px(&mut r);
        assert!(
            px_initial[0] > 200 && px_initial[1] < 80,
            "SnowClump1 must initially be visible (red), got {px_initial:?}"
        );

        // Hide SnowClump1 -> both actors hidden -> blue sky backdrop (not red quad).
        assert!(r.set_actor_visibility("SnowClump1", false));
        assert_eq!(r.is_actor_visible("SnowClump1"), Some(false));
        let rebuilds_before = r.encode_bind_group_rebuilds();
        let px_both_hidden = center_px(&mut r);
        assert!(
            px_both_hidden[2] > px_both_hidden[0] && px_both_hidden[1] > 120,
            "Both actors hidden must render sky backdrop instead of red quad, got {px_both_hidden:?}"
        );

        // Unhide initially-hidden InterpActor_30 -> restores authored transform (bright red!).
        assert!(r.set_actor_visibility("InterpActor_30", true));
        assert_eq!(r.is_actor_visible("InterpActor_30"), Some(true));
        let px_shovel_visible = center_px(&mut r);
        assert!(
            px_shovel_visible[0] > 200 && px_shovel_visible[1] < 80,
            "Unhiding initially_hidden InterpActor_30 must restore authored transform (red), got {px_shovel_visible:?}"
        );

        // Reset restores initial states (InterpActor_30 hidden, SnowClump1 visible) and steady-state
        // visibility toggles perform ZERO bind-group rebuilds.
        r.reset_actor_visibility();
        assert_eq!(r.is_actor_visible("InterpActor_30"), Some(false));
        assert_eq!(r.is_actor_visible("SnowClump1"), Some(true));
        let px_reset = center_px(&mut r);
        assert!(
            px_reset[0] > 200 && px_reset[1] < 80,
            "reset_actor_visibility must restore SnowClump1 visibility, got {px_reset:?}"
        );
        assert_eq!(
            r.encode_bind_group_rebuilds(),
            rebuilds_before,
            "set_actor_visibility toggles must perform ZERO encode bind-group rebuilds"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn normalize_dominant_lightmap_tod_scales_high_sun_linearly() {
        let high_raw = [0.9f32, 0.6, 0.3];
        let want_scaled = [0.3f32, 0.2, 0.1];
        let scaled = normalize_dominant_lightmap_tod(high_raw, 3.0);
        for (got, want) in scaled.iter().zip(want_scaled) {
            assert!((*got - want).abs() < 1e-6, "got {got}, want {want}");
        }
        let base = [0.4f32, 0.5, 0.6];
        assert_eq!(normalize_dominant_lightmap_tod(base, 1.0), base);
        assert_eq!(normalize_dominant_lightmap_tod(base, 0.5), base);
        assert_eq!(normalize_dominant_lightmap_tod(base, f32::NAN), base);
    }

    #[test]
    fn actor_visibility_case_insensitive_multicomponent_and_aggregation() {
        use crate::draw::{DynamicInstanceRef, Instance, MeshData, SectionRange, Vertex};
        use crate::frame::Placement as FramePlacement;
        use crate::material::Blend;
        use crate::scene::{
            ActorPose, ComponentPose, ExportKey, HiddenFlags, Placement as ScenePlacement, Pose,
            Scene, SceneAssets,
        };
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let quad = MeshData {
            path: "Synth.Tri".into(),
            vertices: vec![
                Vertex { position: [0.0, -40.0, -40.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [0.0,  40.0, -40.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0,   0.0,  40.0], normal: [-1.0, 0.0, 0.0], uv: [0.5, 1.0], lightmap_uv: [0.5, 1.0] },
            ],
            indices: vec![0, 1, 2],
            sections: vec![SectionRange { first_index: 0, index_count: 3 }],
            lightmap_uvs: false,
        };
        let mat = constant_slot("Synth.Red", [1.0, 0.1, 0.1], Blend::Opaque);
        let aff = FramePlacement::new([120.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let vis_inst = Instance::new(&aff);
        let mut hid_inst = vis_inst;
        hid_inst.world = zero_scaled_world_at(&vis_inst.world);

        let k_door0 = ExportKey { level: 0, export: 10 };
        let k_door1 = ExportKey { level: 0, export: 11 };
        let k_sh_a = ExportKey { level: 0, export: 20 };
        let k_sh_b = ExportKey { level: 0, export: 21 };

        let mut dyn_map = DetMap::new();
        dyn_map.insert(k_door0, vec![DynamicInstanceRef { batch: 0, instance: 0 }]);
        dyn_map.insert(k_door1, vec![DynamicInstanceRef { batch: 0, instance: 1 }]);
        dyn_map.insert(k_sh_a, vec![DynamicInstanceRef { batch: 0, instance: 2 }]);
        dyn_map.insert(k_sh_b, vec![DynamicInstanceRef { batch: 0, instance: 3 }]);

        let plan = DrawPlan {
            meshes: vec![quad],
            slots: vec![mat],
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
                instances: vec![hid_inst, vis_inst, vis_inst, vis_inst],
                bounds: None,
            }],
            dynamic_placements: dyn_map,
            stats: Default::default(),
        };

        let make_scene_placement = |comp_path: &str, hidden: bool| ScenePlacement {
            path: comp_path.to_string(),
            owner_class: "Engine.InterpActor".to_string(),
            mesh: "Synth.Tri".to_string(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [120.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: hidden,
            },
            materials: Vec::new(),
        };
        let mut scene = Scene::empty("VisCaseTest", SceneAssets::new(std::path::PathBuf::new()));
        // 1. Multi-component actor `LevelA.PersistentLevel.Door_Unique` (2 components, one hidden, one visible)
        //    must retain its unique short-name alias `Door_Unique` and aggregate visibility cleanly.
        // 2. Two distinct actors sharing short name `SharedProp` must NOT alias `SharedProp`
        //    (anti-aliasing guard), while remaining independently controllable via full/component paths.
        scene.placements.insert(
            k_door0,
            make_scene_placement("LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_0", true),
        );
        scene.placements.insert(
            k_door1,
            make_scene_placement("LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_1", false),
        );
        scene.placements.insert(
            k_sh_a,
            make_scene_placement("LevelA.PersistentLevel.SharedProp.StaticMeshComponent_0", false),
        );
        scene.placements.insert(
            k_sh_b,
            make_scene_placement("LevelB.PersistentLevel.SharedProp.StaticMeshComponent_0", false),
        );

        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut |_| Err("no textures".to_string()),
        )
        .expect("build SceneRenderer");
        let registered = r.register_dynamic_actors_from_scene(&scene);
        assert_eq!(registered, 4);

        // Multi-component actor keeps its unique short-name alias & ASCII case-insensitive lookup.
        // Component 10 is hidden, component 11 is visible -> aggregated visible = true, initially_hidden = false.
        assert_eq!(r.is_actor_visible("door_unique"), Some(true));
        assert_eq!(r.is_actor_visible("DOOR_UNIQUE"), Some(true));
        assert_eq!(r.is_actor_initially_hidden("DOOR_UNIQUE"), Some(false));
        assert_eq!(
            r.is_actor_initially_hidden(
                "LEVELA.PERSISTENTLEVEL.DOOR_UNIQUE.STATICMESHCOMPONENT_0"
            ),
            Some(true)
        );
        assert_eq!(
            r.is_actor_visible("levela.persistentlevel.door_unique.staticmeshcomponent_0"),
            Some(false)
        );

        // Hiding via mixed-case short-name hides BOTH components.
        assert!(r.set_actor_visibility("dOoR_uNiQuE", false));
        assert_eq!(r.is_actor_visible("Door_Unique"), Some(false));
        assert_eq!(
            r.is_actor_visible("LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_1"),
            Some(false)
        );

        // Unhiding ONLY component 10 flips aggregated actor visibility back to `true` even while
        // component 11 stays hidden (proves `any()` aggregation rather than first-slot-only).
        assert!(r.set_actor_visibility(
            "LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_0",
            true
        ));
        assert_eq!(r.is_actor_visible("Door_Unique"), Some(true));

        // Distinct actors sharing short name `SharedProp` must NOT alias `"SharedProp"` or `"sharedprop"`.
        assert_eq!(r.is_actor_visible("SharedProp"), None);
        assert!(!r.set_actor_visibility("sharedprop", false));
        assert!(r.set_actor_visibility("LEVELA.PERSISTENTLEVEL.SHAREDPROP", false));
        assert_eq!(
            r.is_actor_visible("levela.persistentlevel.sharedprop"),
            Some(false)
        );
        assert_eq!(
            r.is_actor_visible("levelb.persistentlevel.sharedprop"),
            Some(true)
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}
