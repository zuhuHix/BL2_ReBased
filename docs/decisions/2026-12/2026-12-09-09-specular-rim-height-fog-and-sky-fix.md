## 2026-12-09: Specular maps, Blinn-Phong + comic rim lighting, UE3 exponential height fog, and Sanctuary sky arc fix in `ow-host`

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP2` (`lane/vp2-specular-rim-and-height-fog`).

### Scope

Upgrades `ow-host`'s world shaders (`render.rs`, `terrain_draw.rs`, `bsp_draw.rs`) and material/draw pipeline
(`material.rs`, `draw.rs`, `sanctuary_pillar.rs`) to add:

1. Specular texture candidate extraction (`p_specular`, `specular`, `tex_spec`, `Spec`, `SpecularMap`, and cooked
   `_Spec` / `_SPC` / `_S` texture fallbacks), `specular_color` (`p_SpecColor_SpecPow` / `SpecularColor`), and
   `specular_power` (`SpecularPower` / `p_specpow` / `p_SpecColor_SpecPow.w`, clamped to `[4.0, 128.0]`, default
   `24.0`).
2. Linear GPU upload and binding of specular textures at `@group(1) @binding(7)` (`specular_map`, reusing `upload_bc`
   and `upload_rgba` with a `1x1` linear white fallback), Blinn-Phong specular highlights (dominant sun gated by
   baked shadow `visible` plus dynamic point/spot lights, modulated by Schlick Fresnel), and luminance-gated
   Borderlands 2 comic rim lighting across static meshes, terrain, and BSP.
3. UE3-style exponential height fog with camera/fragment world Z, `HeightFogComponent` density/height falloff along
   the ray (with `dz == 0` guard and non-finite guards), `StartDistance` clamp, `fog_max_opacity`, and warm
   directional sun inscattering while leaving `Pass::Sky` untouched.
4. Root-cause diagnosis and fix for the bright pale-cyan curved arc in `Sanctuary_P`'s daytime sky above Scooter's
   and the central towers.

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, `crates/ow-host/src/lighting.rs`, or `crates/ow-host/src/postprocess.rs` (VP1's
`SCENE_HDR_FORMAT` `Rgba16Float` target and `PostProcessPass` hooks in `render.rs` are preserved intact).

### Root Cause of the Sanctuary Pale-Cyan Sky Arc

Inspection of the installed `Sanctuary_P` packages identified two distinct contributors:

1. **Primary cause — daytime-disabled additive aurora ribbons rendered at full brightness:** `Sanctuary_Light` places
   four `Common_Materials.Sky.BorealisMesh` `InterpActor`s (`InterpActor_1`, `_5`, `_6`, `_7`; `InterpActor_1` sits
   directly in the spawn camera's view above Scooter's and the central towers). Their `MaterialInstanceConstant`s
   inherit `Common_Materials.Sky.Master_ArauraBorealis` (`BLEND_Additive`, `MLM_Unlit`) and are toggled by
   `WillowSeqAct_DayNightCycle_0` via scalar parameter `p_EnableAurara`, whose daytime value is `0.0`. Because
   `ow-host` ignored `p_EnableAurara`, it drew their sole cooked diffuse (`FX_ENV_Misc.Textures.Caustic_Dif`) at full
   additive intensity across the daytime sky, creating the bright pale-cyan curved arc.
2. **Secondary cause — uncalibrated `Sky_Dome` cloud cap opacity:** `Prop_Skybox.Materials.Mati_Sky_Dynamic_INST`
   (`Common_Materials.Sky.Mat_SkyTimeOfDay_Master`) serializes `cloud_cap_opacity = 1.0`, while `Clouds_01` has zero
   red channel near the zenith apex and bright values below it, producing a sharp overhead ring when blended at full
   `1.0`.

### What Changed

- **Material extraction & sky arc fix (`crates/ow-host/src/material.rs`, `crates/ow-host/src/draw.rs`,
  `crates/ow-host/src/sanctuary_pillar.rs`):**
  - Added `is_disabled_aurora` to detect `Common_Materials.Sky.Master_ArauraBorealis` materials with
    `p_EnableAurara <= 0.0` (or non-finite), returning `DiffuseSource::None` so `draw.rs` skips those additive
    ribbons during daytime while preserving them when `p_EnableAurara > 0.0` (nighttime).
  - Added `SkyInputs::effective_cloud_cap_opacity` applying the `0.14` host calibration factor recorded in
    `docs/verification/SANCTUARY_SCENE_IMPORT_GAPS.md` (**UNVERIFIED**).
  - Extracted `specular_candidates`, `specular_color` (default `[0.25, 0.25, 0.25]` when a specular texture is
    present, `[0.12, 0.12, 0.12]` dielectric baseline when absent), and `specular_power` (clamped `[4.0, 128.0]`,
    default `24.0`), filtering out stub textures and forwarding all three onto `MaterialSlot`.
- **World renderer specular, rim, and exponential height fog (`crates/ow-host/src/render.rs`):**
  - Bound linear `specular_map` at `@group(1) @binding(7)` using the existing `fetch(&path, false, &mut upload)` BCn
    / RGBA8 pipeline with a `1x1` linear white fallback and tracked `UploadStats::specular_maps`.
  - Expanded `Material` uniform to `96` bytes (`6 x vec4<f32>`, 16-byte aligned) carrying `rim_strength`,
    `has_specular_map`, `specular_color`, `specular_power`, and `effective_cloud_cap_opacity()`.
  - Implemented Blinn-Phong specular for the dominant sun (gated by `visible`) and dynamic point/spot lights with
    Schlick Fresnel (`0.04 + 0.96 * (1 - NdotV)^5`, lifted to `0.25 + 0.75 * F` when a dedicated specular map is
    present), plus luminance-gated BL2 comic rim lighting (`(1 - NdotV)^3` weighted by upward/sunward orientation and
    `visible`).
  - Upgraded `FogParams` and `fs_main` to UE3-style exponential height fog (packing `height`, `height_falloff`,
    `density`, and `inscatter_strength` into unused `Globals` lanes so `GLOBALS_BYTES` stays `176`), reading
    `HeightFog.height` directly from `SceneLights` when finite (falling back to `DEFAULT_FOG_HEIGHT = 8014.5` when
    absent or non-finite), with exact `dz == 0` horizontal-ray guard, non-finite guards, `StartDistance` clamp,
    `fog_max_opacity`, directional sun inscattering `pow(max(dot(ray_dir, sun_dir), 0.0), 6.0)`, and backwards
    compatibility with `FogParams::linear` when `density == 0.0`. All world, terrain, and BSP shading writes directly
    into VP1's HDR `SCENE_HDR_FORMAT` (`Rgba16Float`) scene buffer.
- **Terrain & BSP shader parity (`crates/ow-host/src/terrain_draw.rs`, `crates/ow-host/src/bsp_draw.rs`):**
  - Added matching `fog_height_params` uniforms, `eval_height_fog_factor`, `eval_fog_inscatter_color`, subtle
    dielectric Blinn-Phong specular, and BL2 comic rim lighting to both WGSL shaders so terrain, roads, BSP, and
    static meshes blend consistently.

### Sanctuary Specular Census (Installed Game, `Sanctuary_P`)

- `381` materials total.
- `214` materials carry `p_SpecColor_SpecPow` vector overrides/defaults.
- `2` materials carry named `Channel::Specular` texture parameters (`Mati_SanctuarySidewalk_Transparent` references
  filtered stub `Common_Textures.Stub.StubWhite_Gray`; `Prop_Tools.Materials.Mati_Swaying_Chains` references non-stub
  `tex_spec = Prop_Tools.Chains_Dif`, uploaded linearly to the GPU).
- `0` standalone cooked `_Spec` / `_SPC` / `_S` textures exist in `Sanctuary_P` (consistent with
  `MATERIAL_LEVEL_V1_VERIFICATION.md`: BL2's `Master_World` packs masks into stripped graphs; the `_Spec` / `_SPC` /
  `_S` fallback path is verified by synthetic unit and GPU tests).

### Verification

- **Static & record checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit & GPU tests (Rust, Temurin JDK 21, `0` compiler warnings, post-rebase onto VP1):**
  - `cargo test -p ow-host --locked -j 8`: `446 passed; 0 failed; 52 ignored` (including specular candidate/color/power
    extraction, daytime aurora suppression & cloud cap calibration, `draw` plan aurora skip/keep, and horizontal /
    upward / downward / non-finite / `HeightFog.height` unit tests).
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 render::tests postprocess::tests terrain_draw::tests bsp_draw::tests --skip sanctuary_spawn_frustum_culling_and_state_dedup_report`:
    `14 passed; 0 failed`, `0` `wgpu` validation errors (including `specular_rim_and_height_fog_render_without_validation_errors`
    and VP1's `hdr_bloom_ssao_tonemap_lut_and_resize_render_with_zero_wgpu_errors`).
  - Pre-rebase full `render::tests -- --ignored --test-threads=1`: `12 passed; 0 failed` (including
    `sanctuary_spawn_frustum_culling_and_state_dedup_report`), `0` `wgpu` validation errors.
- **Installed-game runtime & visual verification (release build under `tools/ue_lock.ps1`, NVIDIA GeForce RTX 5070 Ti Vulkan):**
  - `ow-host --map Sanctuary_P --frames 30 --size 1280x720 --screenshot local/vp2_sanctuary_spec_sky.png`:
    `30` frames presented (`0` skipped), median `16.664 ms`, p95 `17.128 ms`, `495` textures (`378,326,948` bytes),
    `0` candidate textures failed, `0` materials grey, `blended not drawn: 68 with no diffuse` (up from `64`, skipping
    the `4` disabled daytime `BorealisMesh` aurora instances), `0` `wgpu` validation errors.
  - Visual inspection of `local/vp2_sanctuary_spec_sky.png`: pale-cyan curved sky arc and overhead cloud-cap ring are
    completely eliminated; clean sky gradient above Scooter's and the towers; crisp specular highlights and grazing
    rim separation on metal pipes, curbs, steel garage beams, van, and asphalt with dark interiors staying dark;
    distant mountains show smooth atmospheric height-fog depth.
  - `ow-host --slice-gate --windowed`: `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`,
    `1,203` frames presented (`0` skipped), `1,880` draw calls, `ui_wgpu=true`, `603` UI compositor frames, `0` `wgpu`
    validation errors.
- **Real-game parity:** Not run in the original game on this lane (no `bl-sdk` session).

### UNVERIFIED Items

- All host shading, specular, Schlick Fresnel, BL2 comic rim lighting, exponential height-fog falloff (`0.00015`),
  sun inscattering (`0.45`, exponent `6.0`), default specular baselines (`[0.25, 0.25, 0.25]` / `[0.12, 0.12, 0.12]`,
  power `24.0`), default fog height fallback (`8014.5` when `HeightFog` is absent or its `height` is non-finite),
  and `Sky_Dome` cloud cap calibration (`0.14`) are **UNVERIFIED** host approximations until compared side-by-side
  against the running Borderlands 2 D3D9 renderer.
- Dynamic night-time animation of `Master_ArauraBorealis` (`p_EnableAurara > 0.0` driven at runtime by
  `WillowSeqAct_DayNightCycle`) is not wired yet; static material instances with `p_EnableAurara > 0.0` remain
  enabled.
