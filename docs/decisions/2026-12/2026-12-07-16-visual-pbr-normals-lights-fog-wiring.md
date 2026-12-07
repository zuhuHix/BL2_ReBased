## 2026-12-07: Wire V1/V2/V3 into ow-host and upgrade static-mesh PBR normals, emissive, dynamic lights, and distance fog

AI-assisted (Antigravity / Gemini 4 Neon). Lane `V4-PBR-NORMALS-LIGHTS-FOG` (Track V: Sanctuary Visuals & Renderer
Upgrade, Wave 2, on `origin/main` `7b74619b79757f76d1efdcc6fab9166671b869c0`).

### Scope

Wires Wave 1's material channel expansion (`V1`, decision `2026-12-07-15`), terrain decoder & renderer (`V2`, decision
`2026-12-07-14`), and BSP decoder & renderer (`V3`, decision `2026-12-07-13`) end-to-end into `ow-host`, and upgrades
`crates/ow-host/src/render.rs` with clean-room WGSL diffuse tinting, tangent-space normal mapping, emissive glow,
Sanctuary linear distance fog (bypassed on sky domes), and bounded dynamic point/spot lighting.

Files touched:
- `crates/ow-assets/src/scene.rs` and `crates/ow-assets/src/scene/tests.rs`
- `crates/ow-host/src/lighting.rs` and `crates/ow-host/src/lighting/tests.rs`
- `crates/ow-host/src/material.rs`
- `crates/ow-host/src/render.rs` and `crates/ow-host/src/render/tests.rs`
- `crates/ow-host/src/play.rs`
- `crates/ow-host/src/main.rs`
- `crates/ow-host/src/slice_gate/windowed.rs`
- this decision file (`docs/decisions/2026-12/2026-12-07-16-visual-pbr-normals-lights-fog-wiring.md`)

No edits were made to `crates/ow-container/`, `crates/ow-package/`, `src/`, `Cargo.toml`, `Cargo.lock`,
`THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, or `.github/assets/BL2_ReEngine-logo-512.png`. No new external crates were
added.

### What changed

- **On-demand terrain & BSP decode helpers (`crates/ow-assets/src/scene.rs`):**
  - Added `DecodedTerrains`, `DecodedBsp`, `Scene::decode_terrains(&self, defs: &DefStore)`, and
    `Scene::decode_bsp_batches(&self, defs: &DefStore, options: &BspBatchOptions)`.
  - Resolves cross-level `TerrainLayerSetup` and `TerrainMaterial` imports deterministically across `Scene::levels`,
    validates terrain component geometry when present (falling back cleanly to height/hole grid if component decode
    reports an issue), and decodes persistent-level root `Engine.Model` BSP exports into material-grouped batches.
  - Maps with 0 terrain actors or 0 BSP models return empty results with 0 errors. `Scene::placements`, collision,
    `Scene::gaps`, and `ParityMode::Reference` are unchanged.
- **Dynamic point/spot light & height-fog reading (`crates/ow-host/src/lighting.rs`):**
  - Added `DynamicLight`, `DynamicLightKind` (`Point`, `Spot`), `HeightFog`, `MAX_DYNAMIC_LIGHTS = 128`, and
    deterministic bounded selection `select_dynamic_lights` (ported from `tools/prepare_level.py`'s
    `SANCTUARY_LIGHT_SELECTION` spatial-cell quota + `brightness * radius` score + path tie-break when the candidate
    pool exceeds the cap, while retaining all valid finite lights for small scenes).
  - Extended `SceneLights::read` to decode `Engine.StaticLightCollectionActor` (`LightComponents` + `CachedParentToWorld`
    or 64-byte tail matrix fallback), standalone `Engine.PointLightComponent` / `Engine.SpotLightComponent` actors, and
    `Engine.HeightFogComponent`, validating finite floats and skipping disabled lights (`bEnabled = false`).
- **Terrain & BSP material/texture preparation and emissive calibration (`crates/ow-host/src/material.rs`):**
  - Added `BspMaterialPaths`, `MaterialLibrary::prepare_terrain_textures`, and `MaterialLibrary::prepare_bsp_materials`
    so terrain layer diffuse textures and BSP batch diffuse/normal textures (including materials used exclusively by
    terrain or BSP and not by static meshes) are registered and resolved through `DefStore` + `Scene` +
    `MaterialLibrary` prior to GPU upload.
  - Calibrated `Prop_Wiretech.MAT_WireXMasWhite` `emissive_color` to `[2.0, 1.24, 0.56]` (warm amber bulb prominence
    matching `Mati_LightStrips_01`'s `[2.0, 2.0, 2.0]` balance; **UNVERIFIED**).
- **Clean-room WGSL shader & renderer wiring (`crates/ow-host/src/render.rs`, `play.rs`, `main.rs`, `slice_gate/windowed.rs`):**
  - **Diffuse tint (`MaterialSlot.diffuse_tint`):** multiplies sampled diffuse RGB by sanitized linear `diffuse_tint`
    (avoiding double-tinting on untextured `constant` slots).
  - **Tangent-space normal maps (`MaterialSlot.normal_candidates`):** decodes first usable normal candidate into linear
    `Rgba8Unorm` (falling back to 1x1 flat normal `[128, 128, 255, 255]` with perturbation disabled when absent or
    undecodable) and perturbs shading normals via a screen-space cotangent frame computed in uniform control flow and
    guarded against zero/degenerate derivatives so NaN cannot occur.
  - **Emissive glow (`MaterialSlot.emissive_candidates` + `MaterialSlot.emissive_color`):** decodes first usable
    emissive candidate (sRGB), binds a 1x1 white fallback when `emissive_color` is set with no texture candidates or a
    1x1 black fallback otherwise, and adds `emissive / (1 + 0.25 * emissive)` so glowing signs and light strips pop
    without washing out the frame while keeping non-emissive `[0, 1]` lit surfaces strictly linear.
  - **Shared linear distance fog (`FogParams`):** clean-room linear distance fog toward the sky horizon colour (derived
    from decoded `HeightFogComponent` or exposed sky hemisphere when `Lighting::from_scene` runs; disabled in
    `Lighting::viewer()`), shared across static meshes, `TerrainRenderer::to_terrain_uniform()`, and
    `BspRenderer::to_bsp_uniform()`, and **bypassed** on sky dome (`Pass::Sky`) geometry. Additive surfaces attenuate
    with `(1 - fog_factor)` and modulate surfaces fade toward unity.
  - **Bounded dynamic point & spot lights (`pack_dynamic_lights`, `@group(0) @binding(1)`):** uploads up to 128 active
    finite lights into an 8,208-byte uniform buffer and evaluates smooth `(1 - (d/R)^2)^2` window attenuation and
    `smoothstep(cos_outer, cos_inner, cos_theta)` spot cone falloff with normal-mapped `NÂ·L`, while preserving existing
    baked texture/vertex lightmaps and shadowmaps.
  - **Terrain & BSP render-pass integration:** `SceneRenderer` owns optional `TerrainRenderer` and `BspRenderer` drawn
    inside the main scene render pass alongside opaque/masked static meshes (sharing reverse-Z `Depth32Float`, camera
    view-projection, sun/sky lighting, and distance fog) before skinned pawns and back-to-front blended static meshes.
  - Wired into `SceneDrawer`, `PlayDrawer`, `main.rs` (`scene_window` and `play`), and `slice_gate/windowed.rs`,
    logging `terrain: N meshes, M tris; bsp: K batches, P tris` and keeping the Ruffle `wgpu` UI overlay, `--walk`, and
    14/14 `--slice-gate` intact.

### UNVERIFIED visual rules

None of the visual shading, lighting, fog, normal-map, emissive, terrain, or BSP rules below have been confirmed
against a live Borderlands 2 `bl-sdk` session; all remain **UNVERIFIED** host approximations (AGENTS.md rule 7):

1. Clean-room WGSL diffuse tint multiplication and `MaterialSlot.diffuse_tint` resolution rules.
2. Tangent-space normal-map reconstruction via screen-space cotangent frame (`perturb_normal`), normal-map strength
   (`1.0`), and linear `Rgba8Unorm` channel convention (BC5/DXT5nm swizzling is handled by `ow-assets` texture decode).
3. Emissive soft shoulder curve (`e / (1 + 0.25 * e)`), 1x1 white/black fallback rule, and `MAT_WireXMasWhite` /
   `Mati_LightStrips_01` emissive calibration constants.
4. Clean-room linear distance fog formula, Sanctuary horizon colour derivation from `HeightFogComponent` / sky light,
   distance bounds, max opacity, and additive/modulate fog attenuation rules.
5. Dynamic point & spot light spatial selection cap (`MAX_DYNAMIC_LIGHTS = 128`, 2 per 1500 uu cell, `brightness *
   radius` score), smooth `(1 - (d/R)^2)^2` distance attenuation, spot cone `smoothstep`, and additive combination with
   baked lightmaps/shadowmaps under a single exposure scalar.
6. Terrain multi-layer blend weighting, hole/diagonal flags, UV mapping, and neutral snow/rock fallback textures (`V2`).
7. BSP `PolyFlags` visibility mask, default 128 uu texel scale, V orientation, and fallback grey diffuse (`V3`).

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `7b74619b7`):
  - `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'; cargo build --workspace --locked -j 8`: exited 0 with **0 warnings**.
  - `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,445 passed / 0 failed / 63 ignored` across 48 test binaries (new unit tests in `ow-assets::scene::tests`, `ow-host::lighting::tests`, and `ow-host::render::tests`).
  - `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'; cargo test -p ow-host --locked -j 8 -- --ignored bsp_draw::tests terrain_draw::tests ui::tests render::tests`: `9 passed / 0 failed` (including new offscreen GPU smoke test `pbr_normals_tint_emissive_fog_dynamic_lights_and_terrain_bsp_co_render` verifying diffuse tint, tangent-space normal perturbation + degenerate-UV guard, emissive fallback + textured emissive, distance fog + sky bypass, dynamic point + spot lights, and static-mesh + `TerrainRenderer` + `BspRenderer` co-rendering in one reverse-Z pass with **0 `wgpu` validation errors**).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
- Visual and installed-game validation: not run on this feature lane (heavy installed Sanctuary captures are owned by
  Runner R).
- Real-game parity: not run (no real-game `bl-sdk` session granted).

### Sensitive files touched

None (`src/`, `CMakeLists.txt`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `crates/ow-container/`, and
`crates/ow-package/` were not modified).
