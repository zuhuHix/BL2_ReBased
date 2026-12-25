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

mod shaders;
mod types;
mod cache;
mod renderer;

pub use self::shaders::*;
pub use self::types::*;
pub use self::cache::*;
pub use self::renderer::*;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wf4_tests;

#[cfg(test)]
mod perf_gpu_tests;
