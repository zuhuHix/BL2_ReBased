use super::*;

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
pub(super) const INSTANCE_BYTES: u64 = 176;
/// Bytes of one per-vertex light map / `OverrideVertexColors` record in vertex buffer 2:
/// `[s0_bgra: u32, s1_bgra: u32, override_bgra: u32, has_vcolor: u32]`.
pub(super) const VERTEX_LIGHT_BYTES: u64 = 16;
/// Half the width of the band around one half over which a distance-field shadow map goes from shadowed to lit
/// (a host choice: the game's penumbra scale is not read; UNVERIFIED).
pub const DISTANCE_FIELD_HALF_WIDTH: f32 = 0.05;
/// Bytes of the per-frame uniforms: view-projection (64) + 12 core vec4 rows (192) +
/// directional shadow view-projection (64) + 10 shadow/celestial/ToD-specular/SDF/sky/camera/raw-sky vec4 rows (160) = 480 bytes.
pub(super) const GLOBALS_BYTES: u64 = 480;
/// Exact BL2 BasePass linear HDR clamp (`SkyLight/LightMap + baked static fill + emissive`;
/// matches compiled D3D9 BasePass shaders and `#1053` BUG A).
pub const BASEPASS_HDR_CEILING: f32 = 4.0;
/// Finite linear HDR safety ceiling for additive direct sun, dynamic lights, specular, sky dome,
/// aurora ribbons, and fullscreen `HeightFog` (`>= TonemapperRange = 14.0`, matching
/// `terrain_draw.rs` and `bsp_draw.rs`; **UNVERIFIED** host safety ceiling against running
/// `Borderlands2.exe`).
pub const SCENE_HDR_SAFETY_CEILING: f32 = 16.0;
/// Bytes of the pre-fog `EdgeApply` uniform buffer (`2 x vec4<f32>` = 32 bytes).
pub const EDGE_APPLY_UNIFORM_BYTES: u64 = 32;
/// Bytes of the fullscreen `HeightFog` uniform buffer (`mat4x4` + `9 x vec4<f32>` = 208 bytes).
pub(super) const HEIGHT_FOG_UNIFORM_BYTES: u64 = 208;
/// Bytes of the screen-space directional CSM `LightAttenuationTexture` resolve uniform buffer
/// (`2 x mat4x4<f32>` + `3 x vec4<f32>` = 176 bytes).
pub(super) const LIGHT_ATTENUATION_UNIFORM_BYTES: u64 = 176;
/// Bytes of the `SceneColorCopy` / `SceneDepthCopy` fullscreen blit uniform buffer (`1 x vec4<f32>`).
pub(super) const SCENE_COPY_UNIFORM_BYTES: u64 = 16;
/// Exact BL2 classic `HeightFogComponent` inscattering scale `1.0 / ln(2.0)` (`basepass_fog_sky_spec.md` §4.1).
pub const HEIGHT_FOG_INV_LN2: f32 = 1.442_695_04;
/// Exact cooked `Mat_SkyTimeOfDay_Master` `Horizion_track_color_multiplier` (`basepass_fog_sky_spec.md` §5.3).
pub const SKY_HORIZON_TRACK_COLOR_MULT: f32 = 0.20109;
/// Material flag bit (in `material.flags.y`) marking `Master_ArauraBorealis` (`BorealisMesh`) 3D additive sky ribbons.
pub(super) const MATERIAL_FLAG_BOREALIS_AURORA: u32 = 256;
/// Material flag bit (in `material.flags.y`) marking exact compiled `Master_World` 3-zone stacked `p_Masks` colorizer.
pub(super) const MATERIAL_FLAG_MASTER_WORLD_COLORIZE: u32 = 512;
/// Material flag bit (in `material.flags.y`) marking exact compiled `Master_Rocks` snow-on-top & zero specular.
pub(super) const MATERIAL_FLAG_MASTER_ROCKS: u32 = 1024;
/// Material flag bit (in `material.flags.y`) marking exact compiled `Master_IglooWalls` (`3 * IceBlocks_Dif * Snow_Dif`).
pub(super) const MATERIAL_FLAG_MASTER_IGLOO_WALLS: u32 = 2048;
/// Material flag bit (in `material.flags.y`) marking exact compiled `DecalMaterialSpec` (`BLEND_Modulate` / `BLEND_Translucent`).
pub(super) const MATERIAL_FLAG_DECAL_SPEC: u32 = 4096;
/// Material flag bit (in `material.flags.y`) marking Menumap `Foliage3TypeCombiner` / `Mati_MainMenuDeco` /
/// `Mat_MainMenuDeadGrass` DXT1 black-backed masked foliage cards (`MENUMAP-EXACT-1`; **UNVERIFIED**).
pub(super) const MATERIAL_FLAG_FOLIAGE_LUMA_MASK: u32 = 8192;

/// True when `path` is `Menumap`'s dynamic sky dome instance (`Mati_Sky_Dynamic_INST`) whose V-axis
/// horizon cloud UV (`1.7 * v - 0.7`) wraps across the upper dome under SM3 `repeat_sampler`
/// (`MENUMAP-EXACT-1`; strictly scoped so `Glacial_P` / `SouthernShelf_P` / `Sanctuary_P` skies
/// remain untouched).
pub(super) fn is_menumap_sky_slot(path: &str) -> bool {
    path.to_ascii_lowercase().contains("mati_sky_dynamic_inst")
}

/// True when `path` is one of `Menumap`'s `Foliage3TypeCombiner` / `MainMenuDeco` /
/// `MainMenuDeadGrass` masked shrub/grass slots (`MENUMAP-EXACT-1`).
pub(super) fn is_menumap_foliage_slot(path: &str) -> bool {
    let lo = path.to_ascii_lowercase();
    lo.contains("mainmenudeco")
        || lo.contains("mainmenudeadgrass")
        || lo.contains("interludedeco")
        || lo.contains("foliage3typecombiner")
}
/// Resolution (width = height) of the real-time directional sun shadow map (**UNVERIFIED** host rendering).
pub const DIRECTIONAL_SHADOW_MAP_SIZE: u32 = 2048;
/// Reduced directional shadow map resolution used under the `IntegratedGpu` performance profile
/// (`1024x1024` = 4x fewer shadow pixels than `2048x2048`; **UNVERIFIED** host performance profile).
pub const INTEGRATED_GPU_SHADOW_MAP_SIZE: u32 = 1024;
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
/// Maximum discrete point/spot lights evaluated per fragment in `fs_sm3_dynamic_lights`
/// (matching [`DISCRETE_GPU_MAX_DYNAMIC_LIGHTS`] = `64` and strictly bounded by the `128`-entry
/// `LightBuffer.lights` uniform array; **UNVERIFIED** host rendering budget).
pub const SM3_DYNAMIC_LIGHT_MAX_COUNT: u32 = 64;
/// Unshadowed `StaticLightCollectionActor` radiance scale on unlightmapped (`!has_lm`) meshes in
/// `fs_main` and `fs_sm3_dynamic_lights` (approximates UE3 `DynamicLightEnvironmentComponent`
/// visibility attenuation; empirically verified against `Glacial_P` `ORACLE-LIVE-3` `ref_01`–`ref_03`,
/// where lifting linearly to `0.85` regressed `ref_02` SSIM by `-0.0125` and `+8.4 B`; **UNVERIFIED**).
pub const UNLIGHTMAPPED_STATIC_LIGHT_SCALE: f32 = 0.25;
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
pub(super) const LIGHT_CULL_MOVE_THRESHOLD_SQ_UU: f64 = 32.0 * 32.0;
/// Cosine of 3 degrees: camera rotation threshold before re-running dynamic light frustum culling
/// (**UNVERIFIED** host caching heuristic).
pub(super) const LIGHT_CULL_ROTATION_COS_THRESHOLD: f64 = 0.998_629_534_754_573_8;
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
pub(super) const DEFAULT_SKY_GI_TINT: [f32; 3] = [0.78, 0.96, 1.24];
/// Default unit-luminance warm ground bounce tint used when a sunlit scene has no lower sky colour (UNVERIFIED).
pub(super) const DEFAULT_GROUND_GI_TINT: [f32; 3] = [1.08, 0.99, 0.87];
/// Unit-luminance cool arctic snow ground-bounce tint used when a scene's sky lower hemisphere or bright
/// atmospheric fog is cool blue so snow shadows stay crisp arctic blue instead of muddy brown (UNVERIFIED).
pub(super) const COOL_SNOW_GROUND_GI_TINT: [f32; 3] = [0.74, 0.92, 1.32];
/// Soft transition band width (uu) above `HeightFogComponent.Height` over which classic UE3 slab fog
/// tapers smoothly so distant mountain ridges never show a hard cut line (**UNVERIFIED**).
pub const HEIGHT_FOG_SLAB_TAPER_UU: f32 = 900.0;
/// Effective virtual view distance (uu) used when evaluating horizon height fog on `Pass::Sky` geometry
/// so the lower sky dome dissolves seamlessly into distant terrain/glacier fog (**UNVERIFIED**).
pub const SKY_HORIZON_FOG_DISTANCE_UU: f32 = 32_000.0;

/// Depth-only directional sun shadow map caster shader (opaque vertex-only + masked alpha-cutout;
/// **UNVERIFIED** host rendering pass).
pub(super) const SHADOW_SHADER: &str = r#"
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

/// Post-fog / pre-translucency linear-HDR multiplicative comic ink pass (`WillowOutline`
/// `FEdgeDetectionPostProcessBlendPixelShader` for world DPG and
/// `FForegroundEdgeDetectionPostProcessBlendPixelShader` for foreground viewmodel DPG;
/// `ink_lut_hud_spec.md` §1.2-1.4; verified against compiled SM3 shader & UPK, **UNVERIFIED** live).
pub const EDGE_APPLY_SHADER: &str = r#"
struct EdgeApplyUniforms {
    // x = width, y = height, z = near_plane,
    // w = mode bitmask (bit 0 = foreground two-sided, bit 1 = 4-tap cardinal fast mode)
    params: vec4<f32>,
    // x = strength (0..1), y = fog_start_uu, z = fog_density_per_uu, w = fog_max_opacity (0..1)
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

// Reverse-Z opposing-pair convexity ratio `(2*d_c - d_a - d_b) / step_far`: flat affine grazing
// snow slopes evaluate to `0.0` while true silhouettes and 90-degree corners evaluate to `~1.0`
// (UNVERIFIED host shader calibration matching `ink.rs::ink_pair_convexity`).
fn edge_pair_convexity(d_c: f32, d_a: f32, d_b: f32, d_sky: f32) -> f32 {
    let da = select(d_sky, max(d_a, d_sky), d_a > 1e-6);
    let db = select(d_sky, max(d_b, d_sky), d_b > 1e-6);
    let step_far = max(max(d_c - da, d_c - db), 0.0);
    if (step_far <= 1e-7) {
        return 0.0;
    }
    let lap = max(2.0 * d_c - da - db, 0.0);
    return clamp(lap / step_far, 0.0, 1.0);
}

// Smooth grazing-angle anti-blob gate (`0.28..0.58` convexity band; suppresses flat snow-slope
// blobs & shallow midground horizon stripes while keeping crisp 90-deg corners/silhouettes;
// UNVERIFIED host shader calibration matching `ink.rs::ink_grazing_gate`).
fn edge_grazing_gate(curv: f32) -> f32 {
    return smoothstep(0.28, 0.58, curv);
}

// Smooth atmospheric far-horizon ink dissolve (`850..3200 uu` + `0.88` sky-edge softening;
// keeps close foreground actors/props <= 850 uu at 100% crisp BL2 ink while dissolving midground
// snow ridges & distant fogged train ribs into arctic horizon fog; UNVERIFIED live calibration
// matching `ink.rs::ink_far_distance_atten_range`).
fn edge_far_distance_atten(z_c: f32, borders_sky: bool) -> f32 {
    if (z_c <= 850.0) {
        return 1.0;
    }
    if (z_c >= 3200.0) {
        return 0.0;
    }
    let t = clamp((z_c - 850.0) / (3200.0 - 850.0), 0.0, 1.0);
    let u = clamp(1.0 - t, 0.0, 1.0);
    let s = u * u * (3.0 - 2.0 * u);
    let base = s * u;
    if (borders_sky) {
        let sky_mul = 1.0 - 0.88 * t;
        return clamp(base * sky_mul, 0.0, 1.0);
    }
    return base;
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
    let mode_bits = u32(round(max(edge_u.params.w, 0.0)));
    let is_fg = (mode_bits & 1u) != 0u;
    let fast_4tap = (mode_bits & 2u) != 0u;
    let max_c = vec2<i32>(i32(w) - 1, i32(h) - 1);
    let c = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0, 0), max_c);
    let d_c = textureLoad(depth_tex, c, 0);
    let d_sky_cutoff = near_plane * (1.0 / 65000.0);
    if (!(d_c > 1e-6) || (!is_fg && d_c <= d_sky_cutoff)) {
        discard;
    }
    let fog_start = max(edge_u.extra.y, 0.0);
    let fog_k = max(edge_u.extra.z, 0.0);
    let fog_max = clamp(edge_u.extra.w, 0.0, 1.0);
    let has_scene_fog = !is_fg && fog_k > 1e-8 && fog_max > 1e-4;

    // Exact BL2 `FEdgeDetectionPostProcessBlendPixelShader` / `FForegroundEdgeDetectionPostProcessBlendPixelShader`:
    // 2px tap stride at <=1080p scaling proportionally above 1080p, one-sided relative depth
    // `max(z_i / z_c - 1, 0)` for world DPG (two-sided for foreground viewmodel), anisotropic
    // Sobel weights `H=(5, 2)` / `V=(1.2, 1.2)`, `smoothstep(0.10, 1.00, g)` for world (linear
    // `clamp(g, 0, 1)` for foreground), and alpha-test discard when `factor > 244/255`.
    // No invented `3200 uu` cutoff or grazing-angle gate (matches real BL2 `ref_01..05_final.png`).
    let sx = max(i32(round(2.0 * max(w / 1920.0, 1.0))), 1);
    let sy = max(i32(round(2.0 * max(h / 1080.0, 1.0))), 1);
    let edge_lo = 0.10;

    let d_t = load_depth_clamped(c + vec2<i32>(  0, -sy), max_c);
    let d_l = load_depth_clamped(c + vec2<i32>(-sx,   0), max_c);
    let d_r = load_depth_clamped(c + vec2<i32>( sx,   0), max_c);
    let d_b = load_depth_clamped(c + vec2<i32>(  0,  sy), max_c);
    let d_sky = max(near_plane * (1.0 / 65536.0), 1e-10);

    var gx = 0.0;
    var gy = 0.0;
    if (fast_4tap) {
        var r_t = 0.0;
        var r_l = 0.0;
        var r_r = 0.0;
        var r_b = 0.0;
        if (is_fg) {
            r_t = d_c / select(d_sky, max(d_t, d_sky), d_t > 1e-6) - 1.0;
            r_l = d_c / select(d_sky, max(d_l, d_sky), d_l > 1e-6) - 1.0;
            r_r = d_c / select(d_sky, max(d_r, d_sky), d_r > 1e-6) - 1.0;
            r_b = d_c / select(d_sky, max(d_b, d_sky), d_b > 1e-6) - 1.0;
        } else {
            let d_min4 = min(min(d_t, d_l), min(d_r, d_b));
            if (d_min4 > 1e-6 && d_min4 >= d_c * 0.993) {
                discard;
            }
            r_t = select(0.0, max(d_c / select(d_sky, max(d_t, d_sky), d_t > 1e-6) - 1.0, 0.0), d_t < d_c);
            r_l = select(0.0, max(d_c / select(d_sky, max(d_l, d_sky), d_l > 1e-6) - 1.0, 0.0), d_l < d_c);
            r_r = select(0.0, max(d_c / select(d_sky, max(d_r, d_sky), d_r > 1e-6) - 1.0, 0.0), d_r < d_c);
            r_b = select(0.0, max(d_c / select(d_sky, max(d_b, d_sky), d_b > 1e-6) - 1.0, 0.0), d_b < d_c);
        }
        gx = 12.0 * (r_r - r_l);
        gy = 3.6 * (r_t - r_b);
    } else {
        let d_tl = load_depth_clamped(c + vec2<i32>(-sx, -sy), max_c);
        let d_tr = load_depth_clamped(c + vec2<i32>( sx, -sy), max_c);
        let d_bl = load_depth_clamped(c + vec2<i32>(-sx,  sy), max_c);
        let d_br = load_depth_clamped(c + vec2<i32>( sx,  sy), max_c);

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
        gx = 5.0 * (r_tr + r_br - r_tl - r_bl) + 2.0 * (r_r - r_l);
        gy = 1.2 * (r_tl + r_t + r_tr - r_bl - r_b - r_br);
    }

    let g = sqrt(gx * gx + gy * gy);
    var fog_keep = 1.0;
    if (has_scene_fog) {
        let z_c = min(near_plane / d_c, 65000.0);
        if (z_c > fog_start) {
            let fog_dist = z_c - fog_start;
            let raw_t = exp(-min(fog_dist * fog_k, 40.0));
            fog_keep = clamp(max(raw_t, 1.0 - fog_max), 0.0, 1.0);
        }
    }
    let edge = select(smoothstep(edge_lo, 1.00, g) * fog_keep, clamp(g, 0.0, 1.0), is_fg) * strength;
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
pub(super) const HEIGHT_FOG_SHADER: &str = r#"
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
    // xyz = unit sun_dir (toward sun), w = directional sun inscattering strength (0 disables; UNVERIFIED)
    sun_info: vec4<f32>,
};

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var<uniform> fog_u: HeightFogUniforms;

const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;
const SKY_VIRTUAL_DIST: f32 = 100000.0;
// Finite linear HDR safety ceiling (>= TonemapperRange = 14.0; UNVERIFIED against Borderlands2.exe).
const HEIGHT_FOG_HDR_SAFETY_CEILING: f32 = 16.0;

// Length-guarded 3D normalization avoiding NaN/Inf on zero-length inputs.
fn safe_fog_normalize3(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    let ok = len > 1e-6 && len <= 3.0e38;
    return select(fallback, v / max(len, 1e-6), ok);
}

// Guards linear HDR fog inscatter against NaN, +/-Inf, and negative radiance.
fn sanitize_fog_hdr_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = select(0.0, min(c.r, HEIGHT_FOG_HDR_SAFETY_CEILING), c.r >= 0.0 && c.r <= 3.0e38);
    let g = select(0.0, min(c.g, HEIGHT_FOG_HDR_SAFETY_CEILING), c.g >= 0.0 && c.g <= 3.0e38);
    let b = select(0.0, min(c.b, HEIGHT_FOG_HDR_SAFETY_CEILING), c.b >= 0.0 && c.b <= 3.0e38);
    return vec3<f32>(r, g, b);
}

// Clean-room directional sun inscattering phase for fullscreen HeightFog: blends warm sunlit
// horizon haze in the sunward hemisphere when `length(sun_info.xyz) > 0.001` and `sun_info.w > 0.0`,
// and stays an exact zero-op when `sun_info == vec4(0.0)` or disabled (scattering curve exponents,
// weights, and warm tint are UNVERIFIED against running `Borderlands2.exe`).
fn apply_fog_sun_inscatter(
    inscatter: vec3<f32>,
    t_total: f32,
    view_dir: vec3<f32>,
    sun_info: vec4<f32>,
) -> vec3<f32> {
    let base_insc = sanitize_fog_hdr_rgb(inscatter);
    let sun_strength_raw = sun_info.w;
    let sun_len = length(sun_info.xyz);
    if (!(sun_strength_raw > 0.0 && sun_strength_raw <= 3.0e38)
        || !(sun_len > 0.001 && sun_len <= 3.0e38))
    {
        return base_insc;
    }
    let sun_dir = sun_info.xyz / max(sun_len, 1e-6);
    let unit_view = safe_fog_normalize3(view_dir, vec3<f32>(1.0, 0.0, 0.0));
    let cos_theta = clamp(dot(unit_view, sun_dir), -1.0, 1.0);
    let fwd = max(cos_theta, 0.0);
    if (fwd <= 1e-6) {
        return base_insc;
    }
    // Host-tuned forward Mie/horizon phase curve (UNVERIFIED against Borderlands2.exe).
    let broad = pow(max(fwd, 1e-6), 2.5);
    let tight = pow(max(fwd, 1e-6), 10.0);
    let phase = clamp(broad * 0.65 + tight * 0.85, 0.0, 1.5);
    let horizon_bias = 0.55 + 0.45 * (1.0 - clamp(abs(unit_view.z), 0.0, 1.0));
    let fog_opacity = clamp(1.0 - clamp(t_total, 0.0, 1.0), 0.0, 1.0);
    let strength = clamp(sun_strength_raw, 0.0, 2.0);
    let base_luma = dot(base_insc, vec3<f32>(0.2126, 0.7152, 0.0722));
    let warm_tint = vec3<f32>(1.18, 0.96, 0.72);
    let scatter_amp = max(base_luma, fog_opacity * 0.12) * strength * phase * horizon_bias;
    return sanitize_fog_hdr_rgb(base_insc + warm_tint * scatter_amp);
}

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
    let safe_dz = select(dz, 0.001, abs(dz) < 0.001);
    let inv_dz = select(1.0 / safe_dz, 1000.0, abs(dz) < 0.001);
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
        let x_safe = select(x, 1.0, abs(x) < 1e-4);
        let i_line = select((1.0 - exp2(-x_safe)) / x_safe, 0.69314718, abs(x) < 1e-4);
        let tau = max(euclid_dist - start_dist, 0.0) * d_cam * i_line;
        return max(clamp(exp2(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
    }
    let d_eff = max(euclid_dist - start_dist, 0.0);
    let hf = max(height_falloff, 0.0);
    let d_cam = density * exp(-clamp(hf * (eye_z - height), -20.0, 20.0));
    let x = clamp(dz * hf, -20.0, 20.0);
    let x_safe = select(x, 1.0, abs(x) < 1e-4);
    let i_line = select((1.0 - exp(-x_safe)) / x_safe, 1.0, abs(x) < 1e-4);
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
    var ray_dir = safe_fog_normalize3(cam_fwd, vec3<f32>(1.0, 0.0, 0.0));
    if (d_c > 1e-6) {
        let hw = fog_u.inv_view_proj * vec4<f32>(ndc_x, ndc_y, d_c, 1.0);
        let world_pos = hw.xyz / max(abs(hw.w), 1e-6) * sign(hw.w);
        let to_frag = world_pos - eye;
        z_view = max(dot(to_frag, cam_fwd), 0.0);
        euclid_dist = length(to_frag);
        dz = world_pos.z - eye.z;
        ray_dir = safe_fog_normalize3(to_frag, ray_dir);
    } else {
        // Sky dome ray at infinite reverse-Z depth: reconstruct unit ray from near plane clip.z = 1.0.
        let hn = fog_u.inv_view_proj * vec4<f32>(ndc_x, ndc_y, 1.0, 1.0);
        let p_near = hn.xyz / max(abs(hn.w), 1e-6) * sign(hn.w);
        let ray_raw = p_near - eye;
        ray_dir = safe_fog_normalize3(ray_raw, ray_dir);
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
        let lin_insc = apply_fog_sun_inscatter(fog_u.fog1_color_max.rgb * f, 1.0 - f, ray_dir, fog_u.sun_info);
        return vec4<f32>(lin_insc, 1.0 - f);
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
        let out_insc = apply_fog_sun_inscatter(insc, t_total, ray_dir, fog_u.sun_info);
        return vec4<f32>(out_insc, t_total);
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
    let out_insc = apply_fog_sun_inscatter(inscatter, t_total, ray_dir, fog_u.sun_info);
    return vec4<f32>(out_insc, t_total);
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
pub(super) const LIGHT_ATTENUATION_SHADER: &str = r#"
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
pub(super) const SCENE_COPY_SHADER: &str = r#"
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

pub(super) const SHADER: &str = r#"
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
    // xyz = raw cooked SkyLight lower hemisphere (unboosted, for exact lightmapped BasePass),
    // w = optional indoor sky attenuation (0.0 = outdoor/disabled, 1.0 = full indoor occlusion; UNVERIFIED)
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
    // y = packed RGB10 aurora primary linear RGB tint (bit 31 = explicit palette valid; UNVERIFIED)
    // z = packed RGB10 aurora secondary linear RGB tint (bit 31 = explicit palette valid; UNVERIFIED)
    // w = reserved (0u)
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
const BASEPASS_HDR_CEILING: f32 = 4.0;
// Finite linear HDR safety ceiling (>= TonemapperRange = 14.0; UNVERIFIED against Borderlands2.exe).
const SCENE_HDR_SAFETY_CEILING: f32 = 16.0;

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

// Length-guarded 3D vector normalization that never produces NaN/Inf on zero-length inputs.
fn safe_normalize3(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    return select(fallback, v / max(len, 1e-6), len > 1e-6 && len <= 3.0e38);
}

// Guards linear HDR radiance against NaN, +/-Inf, and negative values, clamping to [0.0, ceiling].
fn sanitize_hdr_rgb(c: vec3<f32>, ceiling: f32) -> vec3<f32> {
    let r = select(0.0, min(c.r, ceiling), c.r >= 0.0 && c.r <= 3.0e38);
    let g = select(0.0, min(c.g, ceiling), c.g >= 0.0 && c.g <= 3.0e38);
    let b = select(0.0, min(c.b, ceiling), c.b >= 0.0 && c.b <= 3.0e38);
    return vec3<f32>(r, g, b);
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
        let t_fb = safe_normalize3(cross(up_ref, unit_n), vec3<f32>(1.0, 0.0, 0.0));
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

// Decodes a 10-bit-per-channel packed linear RGB tint in `[0.0, 2.0]` (bit 31 = explicit palette flag),
// falling back cleanly when legacy harnesses leave `dynamic_lights.count.yz == 0u` (UNVERIFIED).
fn unpack_aurora_rgb10(packed: u32, fallback: vec3<f32>) -> vec3<f32> {
    if ((packed & 0x80000000u) == 0u) {
        return fallback;
    }
    let scale = 2.0 / 1023.0;
    let r = f32(packed & 1023u) * scale;
    let g = f32((packed >> 10u) & 1023u) * scale;
    let b = f32((packed >> 20u) & 1023u) * scale;
    return vec3<f32>(r, g, b);
}

// Smooth, physically-bounded Pandoran / Arctic-Glacial night-sky aurora borealis ribbons across
// the upper hemisphere (altitude-gated to `ray_dir.z > 0.08` and early-skipped when
// `intensity <= 1e-5` for bit-identical daytime output; UNVERIFIED host sky-dome shader tuning).
fn eval_glacial_aurora(
    ray_dir: vec3<f32>,
    intensity: f32,
    phase: f32,
    primary_rgb: vec3<f32>,
    secondary_rgb: vec3<f32>,
) -> vec3<f32> {
    if (intensity <= 1e-5 || ray_dir.z <= 0.08) {
        return vec3<f32>(0.0);
    }
    let elev = clamp(ray_dir.z, 0.0, 1.0);
    let v_fade = smoothstep(0.08, 0.22, elev) * (1.0 - smoothstep(0.68, 0.94, elev));
    if (v_fade <= 1e-5) {
        return vec3<f32>(0.0);
    }
    let p_col = clamp(primary_rgb, vec3<f32>(0.0), vec3<f32>(2.0));
    let s_col = clamp(secondary_rgb, vec3<f32>(0.0), vec3<f32>(2.0));
    let palette_peak = max(max(p_col.r, max(p_col.g, p_col.b)), max(s_col.r, max(s_col.g, s_col.b)));
    if (palette_peak <= 1e-5) {
        return vec3<f32>(0.0);
    }

    // Guard atan2 against zenith degeneracy (`ray_dir.xy == 0`).
    let horiz_sq = ray_dir.x * ray_dir.x + ray_dir.y * ray_dir.y;
    let safe_x = select(1.0, ray_dir.x, horiz_sq > 1e-10);
    let safe_y = select(0.0, ray_dir.y, horiz_sq > 1e-10);
    let az = atan2(safe_y, safe_x);
    let dome_uv = ray_dir.xy / (elev + 0.35);
    let t = phase * 6.2831853;

    // Continuous vertical curtain striations across dome_uv (zero seam across atan2 = +/-pi).
    let ray_shimmer_a = 0.62 + 0.38 * value_noise_2d(dome_uv * vec2<f32>(5.2, 1.9) + vec2<f32>(t * 0.28, -t * 0.16));
    let ray_shimmer_b = 0.58 + 0.42 * value_noise_2d(dome_uv * vec2<f32>(3.8, 2.3) + vec2<f32>(-t * 0.21, t * 0.13));

    // Band 1: Primary bright sweeping lower-altitude curtain (sharp lower edge, soft upper trail).
    let wave1 = sin(az * 2.0 + t + 0.6) * 0.078 + sin(az * 5.0 - t * 0.7 + 1.4) * 0.030;
    let d1 = elev - (0.34 + wave1);
    let asym1 = select(d1 * 2.25, d1 * 0.82, d1 > 0.0);
    let band1_core = exp(-min(asym1 * asym1 * 250.0, 20.0));
    let curtain1 = band1_core * ray_shimmer_a;

    // Band 2: Secondary counter-drifting mid-altitude curtain accent.
    let wave2 = sin(az * 2.0 - t * 0.85 + 2.5) * 0.068 + cos(az * 4.0 + t * 0.6) * 0.028;
    let d2 = elev - (0.47 + wave2);
    let asym2 = select(d2 * 2.15, d2 * 0.86, d2 > 0.0);
    let band2_core = exp(-min(asym2 * asym2 * 310.0, 20.0));
    let curtain2 = band2_core * ray_shimmer_b * 0.62;

    // Band 3: Soft high-altitude atmospheric veil linking bands 1 and 2.
    let wave3 = cos(az * 3.0 + t * 0.5 + 0.9) * 0.055;
    let d3 = elev - (0.58 + wave3);
    let asym3 = select(d3 * 1.9, d3 * 0.95, d3 > 0.0);
    let band3_core = exp(-min(asym3 * asym3 * 220.0, 20.0));
    let curtain3 = band3_core * (0.55 + 0.45 * ray_shimmer_b) * 0.34;

    let ribbon_sum = curtain1 + curtain2 + curtain3;
    let total_ribbon = clamp(ribbon_sum, 0.0, 1.35);
    let alt_blend = smoothstep(0.01, 0.15, max(d1, max(d2, d3)));
    let sec_share = (curtain2 * 0.55 + curtain3 * 0.85) / max(ribbon_sum, 1e-4);
    let color_t = clamp(alt_blend * 0.55 + sec_share * 0.45, 0.0, 1.0);
    let ribbon_col = mix(p_col, s_col, color_t);
    let energy = total_ribbon * v_fade * clamp(intensity, 0.0, 2.0) * 0.34;
    return min(ribbon_col * energy, vec3<f32>(1.8));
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
    let safe_dz = select(dz, 0.001, abs(dz) < 0.001);
    let inv_dz = select(1.0 / safe_dz, 1000.0, abs(dz) < 0.001);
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
        let x_safe = select(x, 1.0, abs(x) < 1e-4);
        let i_line = select((1.0 - exp2(-x_safe)) / x_safe, 0.69314718, abs(x) < 1e-4);
        let tau = max(euclid_dist - start_dist, 0.0) * d_cam * i_line;
        return max(clamp(exp2(-min(max(tau, 0.0), 40.0)), 0.0, 1.0), 1.0 - clamp(max_opacity, 0.0, 1.0));
    }
    let d_eff = max(euclid_dist - start_dist, 0.0);
    let hf = max(height_falloff, 0.0);
    let d_cam = density * exp(-clamp(hf * (eye_z - height), -20.0, 20.0));
    let x = clamp(dz * hf, -20.0, 20.0);
    let x_safe = select(x, 1.0, abs(x) < 1e-4);
    let i_line = select((1.0 - exp(-x_safe)) / x_safe, 1.0, abs(x) < 1e-4);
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
        // 6. Scale by Matinee `sky_brightness` and clamp to finite HDR safety ceiling (`16.0 >= TonemapperRange = 14.0`; UNVERIFIED).
        let sky_b = select(material.sky.y, globals.sky_mat_params.x, globals.sky_mat_params.x > 0.0);
        var sky_rgb = sanitize_hdr_rgb(s_col * sky_b, SCENE_HDR_SAFETY_CEILING);

        // Optional procedural celestial fallback only when BorealisMesh / Masks are absent or live-overridden.
        let to_sky = in.world_pos - globals.camera_pos.xyz;
        let ray_dir = safe_normalize3(to_sky, vec3<f32>(1.0, 0.0, 0.0));
        let sunlit_glow = clamp(globals.celestial_b.y, 0.0, 2.0);
        if (sunlit_glow > 0.05) {
            let sun_dir_len = length(globals.sun_dir.xyz);
            let sun_peak = max(globals.sun.r, max(globals.sun.g, globals.sun.b));
            if (sun_dir_len > 1e-4 && sun_dir_len <= 3.0e38 && sun_peak > 1e-3 && ray_dir.z > -0.15) {
                let sun_dir = globals.sun_dir.xyz / max(sun_dir_len, 1e-6);
                let cos_sun = max(dot(ray_dir, sun_dir), 0.0);
                let cos_safe = max(cos_sun, 1e-6);
                let glare_boost = 1.0 + sunlit_glow * 1.10;
                // When cooked `Mat_SkyTimeOfDay_Master` already drives an authored sun spot (`s_spot > 0`),
                // suppress the redundant procedural sharp sun disc/core double-peak before the 16.0 HDR
                // ceiling so two competing sun spots never stack, while preserving gentle wide horizon/Mie
                // scatter (UNVERIFIED against live `Borderlands2.exe`).
                let matinee_spot_atten = select(
                    1.0,
                    clamp(0.45 / (1.0 + 0.12 * max(globals.sky_mat_params.z - 2.0, 0.0)), 0.18, 0.45)
                        / (1.0 + max(s_spot, 0.0) * 0.5),
                    globals.sky_mat_params.z > 2.0,
                );
                let cooked_spot_gate = 1.0 - smoothstep(0.05, 0.45, max(s_spot, 0.0));
                let mie_wide = pow(cos_safe, 4.5) * 0.30 * sunlit_glow;
                let soft_corona = pow(cos_safe, 18.0) * 0.34 * glare_boost;
                let proc_disc = (pow(cos_safe, 160.0) * 0.95 * glare_boost
                    + smoothstep(0.995, 0.9992, cos_sun) * 2.1 * glare_boost) * cooked_spot_gate;
                let sun_halo = (soft_corona + proc_disc + mie_wide) * matinee_spot_atten;
                let horizon_gate = smoothstep(-0.12, 0.08, ray_dir.z);
                let exp_sky = select(0.0, globals.params.x, globals.params.x >= 0.0 && globals.params.x <= 3.0e38);
                let sun_tint = clamp(globals.sun.rgb * exp_sky, vec3<f32>(0.25), vec3<f32>(1.35));
                let glow_col = mix(vec3<f32>(0.90, 0.97, 1.0), sun_tint * vec3<f32>(1.08, 1.04, 0.96), 0.38);
                sky_rgb = sanitize_hdr_rgb(sky_rgb + glow_col * (sun_halo * horizon_gate), SCENE_HDR_SAFETY_CEILING);
            }
        }
        let has_borealis = globals.cam_fwd_ctrl.w > 0.5;
        if (!has_borealis && globals.celestial_a.x > 1e-5) {
            let aurora_pri = unpack_aurora_rgb10(dynamic_lights.count.y, vec3<f32>(0.18, 0.92, 0.72));
            let aurora_sec = unpack_aurora_rgb10(dynamic_lights.count.z, vec3<f32>(0.46, 0.34, 0.96));
            sky_rgb = sanitize_hdr_rgb(
                sky_rgb + eval_glacial_aurora(
                    ray_dir,
                    globals.celestial_a.x,
                    globals.celestial_a.y,
                    aurora_pri,
                    aurora_sec,
                ),
                SCENE_HDR_SAFETY_CEILING,
            );
        }
        if (!has_masks && globals.celestial_a.z > 1e-4) {
            sky_rgb = sanitize_hdr_rgb(
                sky_rgb + eval_sky_starfield(ray_dir, globals.celestial_a.z, globals.celestial_a.w, clamp(cloud, 0.0, 1.0)),
                SCENE_HDR_SAFETY_CEILING,
            );
        }
        if (globals.sky_tint.w > 0.5) {
            sky_rgb = sanitize_hdr_rgb(sky_rgb * max(globals.sky_tint.rgb, vec3<f32>(0.0)), SCENE_HDR_SAFETY_CEILING);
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
        let unit_n = safe_normalize3(in.normal, vec3<f32>(0.0, 0.0, 1.0));
        let view_raw = globals.camera_pos.xyz - in.world_pos;
        let view_dir = safe_normalize3(view_raw, vec3<f32>(0.0, 0.0, 1.0));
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
        var a_rgb = sanitize_hdr_rgb(c_aurora * (f_view * m_ribbon * c_caust * enable_a), SCENE_HDR_SAFETY_CEILING);
        if (globals.sdf_sky_ctrl.w > 0.5) {
            let to_frag = in.world_pos - globals.camera_pos.xyz;
            let euclid = length(to_frag);
            let z_view = max(dot(to_frag, globals.cam_fwd_ctrl.xyz), 0.0);
            let fog_res = eval_combined_height_fog(globals.camera_pos.z, in.world_pos.z, z_view, euclid);
            a_rgb = sanitize_hdr_rgb(a_rgb * clamp(fog_res.transmittance, 0.0, 1.0), SCENE_HDR_SAFETY_CEILING);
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
    var basepass_light = vec3<f32>(1.0, 1.0, 1.0);
    var additive_light = vec3<f32>(0.0, 0.0, 0.0);
    var spec_out = vec3<f32>(0.0, 0.0, 0.0);
    var additive_spec = vec3<f32>(0.0, 0.0, 0.0);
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
        if (is_translucent_water) {
            // Dual-UV panning normal-map ripples + analytical multi-directional wave perturbation
            // driven by live `sky_t` (`celestial_b.z`), deterministic at `sky_t == 0.0` (UNVERIFIED).
            let w_pan_a = vec2<f32>(0.037, -0.029) * sky_t;
            let w_pan_b = vec2<f32>(-0.023, 0.041) * sky_t;
            let w_uv_a = in.uv + w_pan_a;
            let w_uv_b = in.uv * 1.37 + vec2<f32>(0.31, 0.57) + w_pan_b;
            let wn_a = textureSampleGrad(normal_map, colour_sampler, w_uv_a, duv1, duv2).xyz;
            let wn_b = textureSampleGrad(normal_map, colour_sampler, w_uv_b, duv1 * 1.37, duv2 * 1.37).xyz;
            let w_map_xy = ((wn_a.xy * 2.0 - 1.0) + (wn_b.xy * 2.0 - 1.0)) * 0.5 * max(material.flags.z, 0.35);
            let w_phase_a = dot(in.world_pos.xy * 0.017 + in.uv * 5.0, vec2<f32>(1.15, 0.78)) + sky_t * 2.15;
            let w_phase_b = dot(in.world_pos.xy * 0.026 + in.uv * 8.2, vec2<f32>(-0.82, 1.24)) - sky_t * 1.65;
            let w_rip_x = sin(w_phase_a) * 0.16 + cos(w_phase_b) * 0.11;
            let w_rip_y = cos(w_phase_a * 0.93) * 0.14 - sin(w_phase_b * 1.07) * 0.10;
            let w_ts = safe_normalize3(
                vec3<f32>(
                    clamp(w_map_xy.x + w_rip_x, -0.75, 0.75),
                    clamp(w_map_xy.y + w_rip_y, -0.75, 0.75),
                    1.0,
                ),
                vec3<f32>(0.0, 0.0, 1.0),
            );
            n_tangent_z = clamp(w_ts.z, 0.0, 1.0);
            let w_nrm_packed = w_ts * 0.5 + 0.5;
            shaded_n = perturb_normal(unit, dp1, dp2, duv1, duv2, w_nrm_packed, 1.0);
        } else if (material.flags.z > 0.0 && !is_frozen_lake) {
            let map_xy = (normal_texel.xy * 2.0 - 1.0) * material.flags.z;
            let map_z = max(normal_texel.z * 2.0 - 1.0, 0.001);
            let n_ts = safe_normalize3(vec3<f32>(map_xy, map_z), vec3<f32>(0.0, 0.0, 1.0));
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
                let n_ts = safe_normalize3(vec3<f32>(xy_comb, z_comb), vec3<f32>(0.0, 0.0, 1.0));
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
        // Separated sun vs `SkyLight` occlusion flags encoded in `in.l3.w`:
        // - `3.0`: sun-only occluded (`ShadowMode::Occluded`; direct sun `visible = 0.0`,
        //   lightmapped outdoor walls/alcoves/alleys retain outdoor `SkyLight`).
        // - `5.0`: sun + `SkyLight` occluded (`visible = 0.0`, `SkyLight` suppressed).
        // - `6.0`: `SkyLight`-only occluded (`visible = 1.0`, `SkyLight` suppressed).
        // (`UNVERIFIED` host-side sky-vs-sun separation).
        let sun_occluded = in.l3.w > 2.5 && in.l3.w < 3.5;
        let sun_and_sky_occluded = in.l3.w > 4.5 && in.l3.w < 5.5;
        let direct_sun_occluded = sun_occluded || sun_and_sky_occluded;
        let sky_occluded = in.l3.w > 4.5 && in.l3.w < 6.5;
        // Exact compiled D3D9 quadratic SkyLight hemisphere (`basepass_fog_sky_spec.md` §1.4)
        // on lightmapped world geometry using raw cooked SkyLight; linear hemisphere for unlightmapped
        // movers/dynamic fallback (`LightMode::None`).
        let n_up = 0.5 * shaded_n.z + 0.5;
        let n_down = 0.5 - 0.5 * shaded_n.z;
        let w_up = n_up * n_up;
        let w_down = n_down * n_down;
        let raw_sky_up = sanitize_hdr_rgb(globals.raw_sky_upper.rgb, 1e6);
        let raw_sky_lo = sanitize_hdr_rgb(globals.raw_sky_lower.rgb, 1e6);
        let sky_up = sanitize_hdr_rgb(globals.sky_upper.rgb, 1e6);
        let sky_lo = sanitize_hdr_rgb(globals.sky_lower.rgb, 1e6);
        // Honor optional `raw_sky_lower.w` indoor sky attenuation (`0.0` = outdoor/disabled,
        // `1.0` = full occlusion) while guarding zero/NaN sky uniforms. On lightmapped world
        // geometry (`has_lm`), decouple `sky_hemi_lm` from sun-only `sun_occluded` so outdoor
        // shadowed plaza walls/alcoves/alleys keep outdoor `SkyLight` and suppress it only when
        // explicitly `sky_occluded` or indoor-attenuated (`UNVERIFIED` host-side sky-vs-sun
        // separation). Unlightmapped `LightMode::None` indoor doors/movers/props still zero
        // outdoor sky wash via `sky_keep` when `sun_occluded || sky_occluded`.
        let indoor_sky_atten = select(
            0.0,
            clamp(globals.raw_sky_lower.w, 0.0, 1.0),
            globals.raw_sky_lower.w > 0.0 && globals.raw_sky_lower.w <= 3.0e38,
        );
        let sky_keep = select(1.0 - indoor_sky_atten, 0.0, sun_occluded);
        let sky_hemi_lm = select(
            (w_up * raw_sky_up + w_down * raw_sky_lo) * (1.0 - indoor_sky_atten),
            vec3<f32>(0.0),
            sky_occluded,
        );
        var indirect = (w_up * sky_up + w_down * sky_lo) * select(sky_keep, 0.0, sky_occluded);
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
        if (in.l3.w > 3.5 && in.l3.w < 4.5) {
            if (in.shadow_1d.y > 0.5) {
                visible = clamp(in.shadow_1d.x, 0.0, 1.0);
            }
        } else if (sun_occluded) {
            visible = 0.0;
        } else if (sun_and_sky_occluded) {
            visible = 0.0;
        } else if (in.l3.w > 1.5 && in.l3.w < 2.5) {
            let p_x = globals.sdf_sky_ctrl.x;
            let p_y = globals.sdf_sky_ctrl.y;
            let p_z = max(globals.tod_spec_sdf.w, 0.25);
            let s_lin = clamp((shadow_texel + p_x) * p_y, 0.0, 1.0);
            visible = select(0.0, pow(max(s_lin, 1e-6), p_z), s_lin > 0.0);
        } else if (in.l3.w > 0.5 && in.l3.w < 1.5) {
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
            if (!direct_sun_occluded && shadow_strength > 0.0 && globals.shadow_params.w > 0.5) {
                rt_shadow = sample_directional_shadow(in.world_pos, unit, sun_dir);
            }
            // Linear UE3 `LightAttenuationTexture` shadow visibility (avoids squaring PCF penumbras).
            let rt_vis = mix(1.0, rt_shadow, shadow_strength);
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
        let exp_s = select(0.0, globals.params.x, globals.params.x >= 0.0 && globals.params.x <= 3.0e38);
        let dyn_exposed = sanitize_hdr_rgb(dynamic_sum * exp_s, 1e6);
        let static_exposed = static_sum * (globals.params.x * 0.25);
        let static_exposed_safe = sanitize_hdr_rgb(static_exposed, 1e6);
        basepass_light = sanitize_hdr_rgb(indirect * exp_s, 1e6) + static_exposed_safe;
        additive_light = sanitize_hdr_rgb(sun * max(visible, 0.0) * exp_s, 1e6) + dyn_exposed;
        spec_out = sanitize_hdr_rgb(
            (sanitize_hdr_rgb(l_spec_lm, 1e6)
                + spec_albedo * (sanitize_hdr_rgb(static_spec, 1e6) * 0.25)) * exp_s,
            1e6,
        );
        additive_spec = sanitize_hdr_rgb(
            spec_albedo
                * (sanitize_hdr_rgb(sun_spec, 1e6) + sanitize_hdr_rgb(dynamic_spec, 1e6))
                * exp_s,
            1e6,
        );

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
            let sky_glint = clamp(sky_up, vec3<f32>(0.08), vec3<f32>(0.75));
            let glint_tint = select(vec3<f32>(0.85, 0.92, 1.0), vec3<f32>(0.72, 0.86, 0.96), is_translucent_water);
            if (is_translucent_water) {
                // Animated Fresnel sky reflection & ripple shimmer driven by `sky_t` (UNVERIFIED).
                let w_refl_dir = reflect(-view_dir, shaded_n);
                let w_sky_up = clamp(w_refl_dir.z * 0.5 + 0.5, 0.0, 1.0);
                let w_sky_refl = mix(
                    clamp(sky_lo, vec3<f32>(0.04), vec3<f32>(0.45)),
                    sky_glint,
                    w_sky_up,
                );
                let w_shimmer = 0.86 + 0.14 * sin(
                    dot(in.world_pos.xy * 0.021 + in.uv * 6.0, vec2<f32>(1.0, -0.7)) + sky_t * 2.4,
                );
                let w_fres_weight = (0.14 + 0.36 * fres_term) * w_shimmer;
                additive_spec = additive_spec + w_sky_refl * glint_tint * w_fres_weight;
            } else {
                additive_spec = additive_spec + sky_glint * glint_tint * (fres_term * 0.28);
            }
        } else if (is_frozen_ice_sheen && !is_frozen_lake) {
            let ndotv_ice = clamp(dot(shaded_n, view_dir), 0.0, 1.0);
            let ice_fres = pow(max(1.0 - ndotv_ice, 1e-6), 3.2);
            additive_spec = additive_spec + vec3<f32>(0.58, 0.76, 0.90) * (ice_fres * 0.16);
        }
    }
    // Exact BL2 BasePass linear output clamped to [0.0, 4.0] (`SkyLight/LightMap + baked static
    // fill + emissive`; `#1053` BUG A), followed by additive DominantDirectionalLight +
    // DynamicLights + Specular up to the finite HDR safety ceiling (`16.0 >= TonemapperRange = 14.0`;
    // UNVERIFIED against Borderlands2.exe).
    let safe_base_rgb = sanitize_hdr_rgb(base_rgb, 1e6);
    let diffuse_lit = safe_base_rgb * sanitize_hdr_rgb(basepass_light, 1e6);
    let raw_emissive = select(
        sanitize_hdr_rgb(emissive_texel * material.emissive.rgb, BASEPASS_HDR_CEILING),
        vec3<f32>(0.0),
        is_world_map || is_grafitto_decal,
    );
    var rgb = min(diffuse_lit + spec_out + raw_emissive + lake_extra_emissive, vec3<f32>(4.0));
    rgb = sanitize_hdr_rgb(rgb, BASEPASS_HDR_CEILING);
    let additive_lit = safe_base_rgb * sanitize_hdr_rgb(additive_light, 1e6);
    rgb = sanitize_hdr_rgb(
        rgb + additive_lit + sanitize_hdr_rgb(additive_spec, 1e6),
        SCENE_HDR_SAFETY_CEILING,
    );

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
            let safe_t = clamp(fog_res.transmittance, 0.0, 1.0);
            let safe_insc = sanitize_hdr_rgb(fog_res.inscatter, SCENE_HDR_SAFETY_CEILING);
            if (material.params.w > 1.5 && material.params.w < 2.5) {
                rgb = sanitize_hdr_rgb(rgb * safe_t, SCENE_HDR_SAFETY_CEILING);
            } else if (material.params.w >= 2.5) {
                rgb = sanitize_hdr_rgb(mix(vec3<f32>(1.0, 1.0, 1.0), rgb, safe_t), SCENE_HDR_SAFETY_CEILING);
            } else {
                rgb = sanitize_hdr_rgb(rgb * safe_t + safe_insc, SCENE_HDR_SAFETY_CEILING);
            }
        }
    }
    if (material.params.w > 0.5 && material.params.w < 1.5) {
        return vec4<f32>(rgb, out_alpha);
    }
    return vec4<f32>(rgb, 1.0);
}

// Bounded additive dynamic point & spot light pass composited onto HDR SceneColor for SM3-rendered
// opaque/masked static batches (capped at 64 lights matching `DISCRETE_GPU_MAX_DYNAMIC_LIGHTS` within
// the 128-entry `LightBuffer.lights` array, exact UE3 quadratic radial falloff & squared spot cone,
// skipping `is_static_baked` lights on lightmapped instances so lightmapped geometry never
// double-lights; unlightmapped `static_sum` weight calibrated empirically, UNVERIFIED against UE3
// indirect lighting cache).
@fragment
fn fs_sm3_dynamic_lights(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (material.flags.x > 0.5 || material.params.y > 0.5) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let light_count = min(dynamic_lights.count.x, 64u);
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
    let exp_s = select(0.0, globals.params.x, globals.params.x >= 0.0 && globals.params.x <= 3.0e38);
    let safe_base_rgb = sanitize_hdr_rgb(base_rgb, 1e6);
    let safe_spec_albedo = sanitize_hdr_rgb(spec_albedo, 1e6);
    let diffuse_add = safe_base_rgb * (sanitize_hdr_rgb(dynamic_sum * exp_s, 1e6)
        + sanitize_hdr_rgb(static_sum * (exp_s * 0.25), 1e6));
    let spec_add = safe_spec_albedo * sanitize_hdr_rgb(
        (sanitize_hdr_rgb(dynamic_spec, 1e6) + sanitize_hdr_rgb(static_spec, 1e6) * 0.25) * exp_s,
        1e6,
    );
    return vec4<f32>(sanitize_hdr_rgb(diffuse_add + spec_add, SCENE_HDR_SAFETY_CEILING), 0.0);
}

// Lean dedicated sky-dome fragment entry point (`Pass::Sky`): executes ONLY the 12 sky/cloud/star
// texture fetches + `Mat_SkyTimeOfDay_Master` sky/aurora/starfield math (cutting 25 -> 12 texture
// fetches per sky pixel compared to monolithic `fs_main`; bit-identical sky output).
@fragment
fn fs_sky(in: VertexOut) -> @location(0) vec4<f32> {
    let sky_col = select(material.sky.x, globals.fog2_extra.z, globals.fog2_extra.w > 0.5);
    let u_tod = fract(sky_col);
    let sky_t = globals.celestial_b.z;
    // Exact Mat_SkyTimeOfDay_Master texture lookups (12 fetches, hoisted in uniform control flow).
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

    let k_r = sky_ctrl.r;
    let k_g = sky_ctrl.g;
    let k_b = sky_ctrl.b;
    let horiz_mult = select(0.20109, globals.celestial_b.w, globals.celestial_b.w > 0.0);
    let c_grad = (0.25 * sky_t0 + 0.25 * sky_tu + 0.50 * sky_tv) * horiz_mult;
    let sun_spot_b = select(2.0, globals.sky_mat_params.z, globals.sky_mat_params.z > 0.0);
    let s_spot = sky_spot_tex.b * sun_spot_b * k_b;
    var s_col = c_grad * (1.0 + s_spot);
    let has_masks = material.specular.w > 0.5;
    if (has_masks) {
        let m_star = 3.0 * mask_rot_g * mask_15_r * mask_1_b;
        let o_cloud = 1.0 - clamp(3.0 * sky_occ_tex.b, 0.0, 1.0);
        s_col = s_col + vec3<f32>(m_star * o_cloud * k_g);
    }
    let c_hor = mix(sky_hor_tex.g, sky_hor_tex.r, k_r);
    let cap_op = select(material.sky.w, globals.sky_mat_params.w, globals.sky_mat_params.w > 0.0);
    let c_cap = select(0.0, mask_cap1_g * mask_cap2_g * mask_1_b * cap_op, has_masks);
    let base_cloud_b = select(material.sky.z, globals.sky_mat_params.y, globals.sky_mat_params.y >= 0.0);
    let cloud_scale = select(1.0, clamp(globals.celestial_b.x, 0.0, 4.0), globals.celestial_b.x > 0.0);
    let eff_cloud_b = base_cloud_b * cloud_scale;
    s_col = s_col + vec3<f32>((c_hor + k_r * c_cap) * eff_cloud_b);
    let sky_b = select(material.sky.y, globals.sky_mat_params.x, globals.sky_mat_params.x > 0.0);
    var sky_rgb = sanitize_hdr_rgb(s_col * sky_b, SCENE_HDR_SAFETY_CEILING);

    let to_sky = in.world_pos - globals.camera_pos.xyz;
    let ray_dir = safe_normalize3(to_sky, vec3<f32>(1.0, 0.0, 0.0));
    let sunlit_glow = clamp(globals.celestial_b.y, 0.0, 2.0);
    if (sunlit_glow > 0.05) {
        let sun_dir_len = length(globals.sun_dir.xyz);
        let sun_peak = max(globals.sun.r, max(globals.sun.g, globals.sun.b));
        if (sun_dir_len > 1e-4 && sun_dir_len <= 3.0e38 && sun_peak > 1e-3 && ray_dir.z > -0.15) {
            let sun_dir = globals.sun_dir.xyz / max(sun_dir_len, 1e-6);
            let cos_sun = max(dot(ray_dir, sun_dir), 0.0);
            let cos_safe = max(cos_sun, 1e-6);
            let glare_boost = 1.0 + sunlit_glow * 1.10;
            let matinee_spot_atten = select(
                1.0,
                clamp(0.45 / (1.0 + 0.12 * max(globals.sky_mat_params.z - 2.0, 0.0)), 0.18, 0.45)
                    / (1.0 + max(s_spot, 0.0) * 0.5),
                globals.sky_mat_params.z > 2.0,
            );
            let cooked_spot_gate = 1.0 - smoothstep(0.05, 0.45, max(s_spot, 0.0));
            let mie_wide = pow(cos_safe, 4.5) * 0.30 * sunlit_glow;
            let soft_corona = pow(cos_safe, 18.0) * 0.34 * glare_boost;
            let proc_disc = (pow(cos_safe, 160.0) * 0.95 * glare_boost
                + smoothstep(0.995, 0.9992, cos_sun) * 2.1 * glare_boost) * cooked_spot_gate;
            let sun_halo = (soft_corona + proc_disc + mie_wide) * matinee_spot_atten;
            let horizon_gate = smoothstep(-0.12, 0.08, ray_dir.z);
            let exp_sky = select(0.0, globals.params.x, globals.params.x >= 0.0 && globals.params.x <= 3.0e38);
            let sun_tint = clamp(globals.sun.rgb * exp_sky, vec3<f32>(0.25), vec3<f32>(1.35));
            let glow_col = mix(vec3<f32>(0.90, 0.97, 1.0), sun_tint * vec3<f32>(1.08, 1.04, 0.96), 0.38);
            sky_rgb = sanitize_hdr_rgb(sky_rgb + glow_col * (sun_halo * horizon_gate), SCENE_HDR_SAFETY_CEILING);
        }
    }
    let has_borealis = globals.cam_fwd_ctrl.w > 0.5;
    if (!has_borealis && globals.celestial_a.x > 1e-5) {
        let aurora_pri = unpack_aurora_rgb10(dynamic_lights.count.y, vec3<f32>(0.18, 0.92, 0.72));
        let aurora_sec = unpack_aurora_rgb10(dynamic_lights.count.z, vec3<f32>(0.46, 0.34, 0.96));
        sky_rgb = sanitize_hdr_rgb(
            sky_rgb + eval_glacial_aurora(
                ray_dir,
                globals.celestial_a.x,
                globals.celestial_a.y,
                aurora_pri,
                aurora_sec,
            ),
            SCENE_HDR_SAFETY_CEILING,
        );
    }
    if (!has_masks && globals.celestial_a.z > 1e-4) {
        let cloud_star = textureSampleLevel(data, colour_sampler, in.uv, 0.0).r;
        sky_rgb = sanitize_hdr_rgb(
            sky_rgb + eval_sky_starfield(ray_dir, globals.celestial_a.z, globals.celestial_a.w, clamp(cloud_star, 0.0, 1.0)),
            SCENE_HDR_SAFETY_CEILING,
        );
    }
    if (globals.sky_tint.w > 0.5) {
        sky_rgb = sanitize_hdr_rgb(sky_rgb * max(globals.sky_tint.rgb, vec3<f32>(0.0)), SCENE_HDR_SAFETY_CEILING);
    }
    return vec4<f32>(sky_rgb, 1.0);
}

// Lean opaque/masked standard-material fragment entry point (`material.flags.x < 0.5` and
// `mat_flags == 0u`): drops all 12 sky fetches, all 5 special-material fetches, and sky UV trig,
// cutting 25 -> 7 texture fetches per pixel while staying bit-identical to `fs_main` for standard
// opaque and alpha-tested masked geometry.
@fragment
fn fs_opaque_basic(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let texel = textureSample(colour, colour_sampler, in.uv);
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

    let base = texel * material.color;
    if (material.params.z > 0.5 && base.a < material.params.x) {
        discard;
    }
    var base_rgb = base.rgb;
    var basepass_light = vec3<f32>(1.0, 1.0, 1.0);
    var additive_light = vec3<f32>(0.0, 0.0, 0.0);
    var spec_out = vec3<f32>(0.0, 0.0, 0.0);
    var additive_spec = vec3<f32>(0.0, 0.0, 0.0);

    if (material.params.y < 0.5) {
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
        if (material.flags.z > 0.0) {
            let map_xy = (normal_texel.xy * 2.0 - 1.0) * material.flags.z;
            let map_z = max(normal_texel.z * 2.0 - 1.0, 0.001);
            let n_ts = safe_normalize3(vec3<f32>(map_xy, map_z), vec3<f32>(0.0, 0.0, 1.0));
            n_tangent_z = clamp(n_ts.z, 0.0, 1.0);
            shaded_n = perturb_normal(unit, dp1, dp2, duv1, duv2, normal_texel, material.flags.z);
        }
        let view_raw = globals.camera_pos.xyz - in.world_pos;
        let view_len = length(view_raw);
        var view_dir = vec3<f32>(0.0, 0.0, 1.0);
        if (view_len > 1e-6) {
            view_dir = view_raw / view_len;
        }
        let is_unmapped_default_spec = material.emissive.w < 0.5
            && (all(abs(material.specular.rgb - vec3<f32>(0.12, 0.12, 0.12)) < vec3<f32>(1e-4))
                || all(abs(material.specular.rgb - vec3<f32>(0.06, 0.06, 0.06)) < vec3<f32>(1e-4)));
        var spec_albedo = select(
            max(specular_texel * material.specular.rgb, vec3<f32>(0.0)),
            vec3<f32>(0.0),
            is_unmapped_default_spec,
        );
        if (material.snow.w > 0.0) {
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
            spec_albedo = spec_albedo * (1.0 - snow_mask);
        }
        let reflect_dir = reflect(-view_dir, shaded_n);
        let spec_power = clamp(material.specular.w, 4.0, 128.0);
        let v_ts_lm = view_to_tangent_space(unit, view_dir, dp1, dp2, duv1, duv2);

        let has_lm = in.l2.w > 0.5;
        let sun_occluded = in.l3.w > 2.5 && in.l3.w < 3.5;
        let sun_and_sky_occluded = in.l3.w > 4.5 && in.l3.w < 5.5;
        let direct_sun_occluded = sun_occluded || sun_and_sky_occluded;
        let sky_occluded = in.l3.w > 4.5 && in.l3.w < 6.5;

        let n_up = 0.5 * shaded_n.z + 0.5;
        let n_down = 0.5 - 0.5 * shaded_n.z;
        let w_up = n_up * n_up;
        let w_down = n_down * n_down;
        let raw_sky_up = sanitize_hdr_rgb(globals.raw_sky_upper.rgb, 1e6);
        let raw_sky_lo = sanitize_hdr_rgb(globals.raw_sky_lower.rgb, 1e6);
        let sky_up = sanitize_hdr_rgb(globals.sky_upper.rgb, 1e6);
        let sky_lo = sanitize_hdr_rgb(globals.sky_lower.rgb, 1e6);
        let indoor_sky_atten = select(
            0.0,
            clamp(globals.raw_sky_lower.w, 0.0, 1.0),
            globals.raw_sky_lower.w > 0.0 && globals.raw_sky_lower.w <= 3.0e38,
        );
        let sky_keep = select(1.0 - indoor_sky_atten, 0.0, sun_occluded);
        let sky_hemi_lm = select(
            (w_up * raw_sky_up + w_down * raw_sky_lo) * (1.0 - indoor_sky_atten),
            vec3<f32>(0.0),
            sky_occluded,
        );
        var indirect = (w_up * sky_up + w_down * sky_lo) * select(sky_keep, 0.0, sky_occluded);
        var l_spec_lm = vec3<f32>(0.0);
        let has_spec = max(spec_albedo.r, max(spec_albedo.g, spec_albedo.b)) > 1e-6;
        if (has_lm) {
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

        var visible = 1.0;
        if (in.l3.w > 3.5 && in.l3.w < 4.5) {
            if (in.shadow_1d.y > 0.5) {
                visible = clamp(in.shadow_1d.x, 0.0, 1.0);
            }
        } else if (direct_sun_occluded) {
            visible = 0.0;
        } else if (in.l3.w > 1.5 && in.l3.w < 2.5) {
            let p_x = globals.sdf_sky_ctrl.x;
            let p_y = globals.sdf_sky_ctrl.y;
            let p_z = max(globals.tod_spec_sdf.w, 0.25);
            let s_lin = clamp((shadow_texel + p_x) * p_y, 0.0, 1.0);
            visible = select(0.0, pow(max(s_lin, 1e-6), p_z), s_lin > 0.0);
        } else if (in.l3.w > 0.5 && in.l3.w < 1.5) {
            visible = shadow_texel;
        }

        var sun = vec3<f32>(0.0, 0.0, 0.0);
        var sun_spec = vec3<f32>(0.0, 0.0, 0.0);
        let sun_len = length(globals.sun_dir.xyz);
        let shadow_strength = clamp(globals.shadow_params.x, 0.0, 1.0);
        var rt_shadow = 1.0;
        if (sun_len > 1e-6) {
            let sun_dir = globals.sun_dir.xyz / sun_len;
            let sun_ndotl = dot(shaded_n, sun_dir);
            if (!direct_sun_occluded && shadow_strength > 0.0 && globals.shadow_params.w > 0.5) {
                rt_shadow = sample_directional_shadow(in.world_pos, unit, sun_dir);
            }
            let rt_vis = mix(1.0, rt_shadow, shadow_strength);
            visible = visible * rt_vis;
            if (sun_ndotl > 1e-6) {
                sun = globals.sun.rgb * sun_ndotl;
                if (visible > 0.0 && has_spec) {
                    let rdotl = dot(reflect_dir, sun_dir);
                    if (rdotl > 1e-6) {
                        sun_spec = globals.sun.rgb * (pow(max(rdotl, 1e-6), spec_power) * visible);
                    }
                }
            }
        }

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
        let exp_s = select(0.0, globals.params.x, globals.params.x >= 0.0 && globals.params.x <= 3.0e38);
        let dyn_exposed = sanitize_hdr_rgb(dynamic_sum * exp_s, 1e6);
        let static_exposed = static_sum * (globals.params.x * 0.25);
        let static_exposed_safe = sanitize_hdr_rgb(static_exposed, 1e6);
        basepass_light = sanitize_hdr_rgb(indirect * exp_s, 1e6) + static_exposed_safe;
        additive_light = sanitize_hdr_rgb(sun * max(visible, 0.0) * exp_s, 1e6) + dyn_exposed;
        spec_out = sanitize_hdr_rgb(
            (sanitize_hdr_rgb(l_spec_lm, 1e6)
                + spec_albedo * (sanitize_hdr_rgb(static_spec, 1e6) * 0.25)) * exp_s,
            1e6,
        );
        additive_spec = sanitize_hdr_rgb(
            spec_albedo
                * (sanitize_hdr_rgb(sun_spec, 1e6) + sanitize_hdr_rgb(dynamic_spec, 1e6))
                * exp_s,
            1e6,
        );
    }

    let safe_base_rgb = sanitize_hdr_rgb(base_rgb, 1e6);
    let diffuse_lit = safe_base_rgb * sanitize_hdr_rgb(basepass_light, 1e6);
    let raw_emissive = sanitize_hdr_rgb(emissive_texel * material.emissive.rgb, BASEPASS_HDR_CEILING);
    var rgb = min(diffuse_lit + spec_out + raw_emissive, vec3<f32>(4.0));
    rgb = sanitize_hdr_rgb(rgb, BASEPASS_HDR_CEILING);
    let additive_lit = safe_base_rgb * sanitize_hdr_rgb(additive_light, 1e6);
    rgb = sanitize_hdr_rgb(
        rgb + additive_lit + sanitize_hdr_rgb(additive_spec, 1e6),
        SCENE_HDR_SAFETY_CEILING,
    );

    let run_inline_fog = globals.sdf_sky_ctrl.z > 0.5;
    let allow_fog = material.sky.w < 0.5;
    let fog_max = clamp(globals.sky_upper.w, 0.0, 1.0);
    let fog2_max = clamp(globals.fog2_color_max.w, 0.0, 1.0);
    if (run_inline_fog && allow_fog && (fog_max > 0.0 || fog2_max > 0.0)) {
        let to_frag = in.world_pos - globals.camera_pos.xyz;
        let euclid = length(to_frag);
        let z_view = max(dot(to_frag, globals.cam_fwd_ctrl.xyz), 0.0);
        let fog_res = eval_combined_height_fog(globals.camera_pos.z, in.world_pos.z, z_view, euclid);
        if (fog_res.transmittance < 0.99999) {
            let safe_t = clamp(fog_res.transmittance, 0.0, 1.0);
            let safe_insc = sanitize_hdr_rgb(fog_res.inscatter, SCENE_HDR_SAFETY_CEILING);
            rgb = sanitize_hdr_rgb(rgb * safe_t + safe_insc, SCENE_HDR_SAFETY_CEILING);
        }
    }
    return vec4<f32>(rgb, 1.0);
}
"#;

/// Returns the full WGSL source of the main scene shader (`vs_main`, `fs_main`, and
/// `fs_sm3_dynamic_lights`) for shader validation and headless GPU tests.
pub fn scene_wgsl_source() -> &'static str {
    SHADER
}

/// Returns the full WGSL source of the fullscreen `HeightFog` pass (`vs_height_fog`,
/// `fs_height_fog`) for shader validation and headless GPU tests.
pub fn height_fog_wgsl_source() -> &'static str {
    HEIGHT_FOG_SHADER
}

/// Returns `GLOBALS_BYTES` (`480`) for layout invariant verification in integration tests.
pub const fn globals_uniform_bytes() -> u64 {
    GLOBALS_BYTES
}

/// Returns `HEIGHT_FOG_UNIFORM_BYTES` (`208`) for layout invariant verification in integration tests.
pub const fn height_fog_uniform_bytes_len() -> u64 {
    HEIGHT_FOG_UNIFORM_BYTES
}

/// The 16 floats of a matrix, column by column.
pub(super) fn matrix_bytes(m: &Mat4, out: &mut Vec<u8>) {
    for v in m.cols.iter().flatten() {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// One instance as the instance buffer holds it ([`INSTANCE_BYTES`]).
/// `light`/`shadow` false drop the instance's light map or shadow map (their textures did not decode).
pub(super) fn instance_bytes(i: &Instance, light: bool, shadow: bool, out: &mut Vec<u8>) {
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

/// Encoded `in.l3.w` value for sun-only occlusion (`ShadowMode::Occluded`; lightmapped meshes
/// preserve outdoor `SkyLight` hemisphere radiance; `UNVERIFIED` host-side sky-vs-sun separation).
pub const SHADOW_MODE_SUN_ONLY_OCCLUDED: f32 = 3.0;
/// Encoded `in.l3.w` value for combined sun + `SkyLight` occlusion (`UNVERIFIED` host-side).
pub const SHADOW_MODE_SUN_AND_SKY_OCCLUDED: f32 = 5.0;
/// Encoded `in.l3.w` value for `SkyLight`-only occlusion (`UNVERIFIED` host-side).
pub const SHADOW_MODE_SKY_ONLY_OCCLUDED: f32 = 6.0;

/// Pure-CPU mirror of `SHADER` (`fs_main`) `sky_hemi_lm` evaluation for lightmapped meshes
/// (`UNVERIFIED` host-side sky-vs-sun separation).
///
/// - Preserves full quadratic D3D9 `SkyLight` hemisphere radiance on outdoor sun-only occluded
///   meshes (`sun_occluded == true && sky_occluded == false`).
/// - Suppresses `SkyLight` to `[0.0; 3]` when `sky_occluded == true` and scales by
///   `1.0 - clamp(indoor_sky_atten, 0.0, 1.0)` when `indoor_sky_atten` is finite and positive.
/// - Guards NaN/Inf/negative inputs cleanly to finite non-negative linear RGB.
pub fn evaluate_lightmapped_sky_hemi(
    normal_z: f32,
    raw_sky_upper: [f32; 3],
    raw_sky_lower: [f32; 3],
    indoor_sky_atten: f32,
    _sun_occluded: bool,
    sky_occluded: bool,
) -> [f32; 3] {
    if sky_occluded {
        return [0.0; 3];
    }
    let nz = if normal_z.is_finite() {
        normal_z.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let n_up = 0.5 * nz + 0.5;
    let n_down = 0.5 - 0.5 * nz;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    let sanitize_ch = |v: f32| -> f32 {
        if v.is_finite() && v > 0.0 {
            v.min(1.0e6)
        } else {
            0.0
        }
    };
    let atten = if indoor_sky_atten.is_finite()
        && indoor_sky_atten > 0.0
        && indoor_sky_atten <= 3.0e38
    {
        indoor_sky_atten.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let keep = 1.0 - atten;
    [
        (w_up * sanitize_ch(raw_sky_upper[0]) + w_down * sanitize_ch(raw_sky_lower[0])) * keep,
        (w_up * sanitize_ch(raw_sky_upper[1]) + w_down * sanitize_ch(raw_sky_lower[1])) * keep,
        (w_up * sanitize_ch(raw_sky_upper[2]) + w_down * sanitize_ch(raw_sky_lower[2])) * keep,
    ]
}

/// Sanitizes a linear RGB triple: falls back to `default` if any component is non-finite or negative.
pub(super) fn sanitize_rgb(rgb: [f32; 3], default: [f32; 3]) -> [f32; 3] {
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

