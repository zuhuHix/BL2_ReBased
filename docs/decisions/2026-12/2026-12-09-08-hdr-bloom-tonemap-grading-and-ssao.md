## 2026-12-09: HDR render pipeline, multi-pass bloom, filmic tonemap/grading, and reverse-Z SSAO

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP1` (`lane/vp1-hdr-bloom-tonemap-grading`).

### Scope

Upgrades `ow-host`'s world scene render target from 8-bit SDR to `Rgba16Float` HDR, adds decoded
`WorldInfo.DefaultPostProcessSettings` / `PostProcessVolume` settings and `HeightFogComponent.Height` in
`crates/ow-host/src/lighting.rs`, and introduces a modular multi-pass post-processing pipeline in
`crates/ow-host/src/postprocess.rs` (quarter-res separable Gaussian bloom, paired reverse-Z screen-space ambient
occlusion, ACES filmic tone mapping, BL2 colour grading / optional 256x16 3D LUT sampling, and combined comic ink
resolve).

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, `crates/ow-host/src/render.rs`'s `SHADER` diffuse/normal/specular/fog maths (owned by
VP2), the comic ink edge algorithm (owned by VP3), or `ParityMode::Reference` behaviour.

### What Changed

1. **Level post-process and height-fog Z decoding (`crates/ow-host/src/lighting.rs`, `crates/ow-host/src/lighting/tests.rs`):**
   - Added `#[non_exhaustive] pub struct PostProcessSettings` (with `Default`, `sanitized()`, `summary()`, and
     `decode_color_grading_lut`) plus `pub post_process: Option<PostProcessSettings>` and
     `pub post_process_volumes: Vec<PostProcessSettings>` on `SceneLights`.
   - Decoded `WorldInfo.DefaultPostProcessSettings` and enabled `PostProcessVolume` actors (`Settings`, `bUnbound`,
     `Priority`, `bEnableBloom`, `Bloom_Scale`, `Bloom_Threshold`, `Bloom_Tint`, `Scene_TonemapperScale`,
     `Scene_Desaturation`, `Scene_Shadows`, `Scene_MidTones`, `Scene_HighLights`, and `ColorGrading_LookupTable`
     path + `(PackageId, export)` holder) matching `tools/prepare_level.py:2473-2489`.
   - Global selection policy (`select_global_post_process`): prefers the highest-priority enabled unbound
     `PostProcessVolume` (inheriting `WorldInfo`'s LUT if the volume does not specify one), falling back to
     `WorldInfo.DefaultPostProcessSettings`; bounded volumes are recorded without overriding the whole map.
   - Added `pub height: f32` on `HeightFog`, decoded from `HeightFogComponent.Height` (matching
     `tools/prepare_level.py:2440`).
   - Logged the decoded post-process summary (and any decoded LUT dimensions) on map load in
     `crates/ow-host/src/main.rs`.

2. **HDR `Rgba16Float` post-processing pipeline (`crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/postprocess/tests.rs`):**
   - Defined `SCENE_HDR_FORMAT = wgpu::TextureFormat::Rgba16Float` so emissive surfaces (> 1.0 radiance), additive
     VFX, and sunlit highlights preserve HDR headroom prior to tone mapping.
   - Added 3-pass quarter-resolution separable Gaussian bloom (`fs_bright_downsample` 4-tap box downsample +
     soft-knee max-channel bright extract with firefly clamp, followed by 9-tap separable horizontal and vertical
     Gaussian blur via 5 bilinear taps).
   - Added fast 8-tap paired symmetric reverse-Z SSAO inside the final fullscreen resolve pass (`compute_reverse_z_ssao`)
     using the existing `Depth32Float` buffer (zero extra geometry passes), with sky-pixel bypass (`d <= 1e-6`),
     range-checked foreground silhouette rejection (no dark halos), affine flat-plane cancellation, smooth distance
     fade past ~1400-2800 uu, and subtle crevice darkening capped at `0.38`.
   - Added ACES filmic tone mapping modulated by `Scene_TonemapperScale`, plus BL2 colour grading in display-gamma
     space: trilinear 16^3 lookup when a 256x16 `ColorGrading_LookupTable` decodes, otherwise decoded
     `Scene_Shadows` / `Scene_MidTones` / `Scene_HighLights` / `Scene_Desaturation`.
   - Preserved the existing comic ink outline pass (`compute_ink_alpha`) inside the same fullscreen resolve pass,
     with a linear passthrough mode (`hdr_enabled = false`) for bare unit-test `SceneRenderer::new` fixtures while
     enabling full HDR post-processing in `SceneDrawer`, `PlayDrawer`, and `--slice-gate --windowed`.

3. **HDR scene-format wiring (`crates/ow-host/src/render.rs`, `lib.rs`, `terrain_draw.rs`, `bsp_draw.rs`, `vfx.rs`, `play.rs`, `slice_gate/windowed.rs`, `main.rs`, `anim/pawns/tests.rs`):**
   - Added `supports_scene_target(format)` (8-bit RGBA/BGRA or `Rgba16Float`) while keeping `capture_order(format)`
     strictly 8-bit for CPU PNG readback.
   - Exposed `SceneRenderer::scene_color_format()` (`Rgba16Float`), `set_post_process()`, `set_hdr_post_process()`,
     `hdr_post_process()`, and `post_process_mut()`.
   - Wired all pipelines rendered inside `SceneRenderer::encode_with` (`SceneRenderer` static/sky/blended,
     `TerrainRenderer`, `BspRenderer`, `VfxRenderer`, `PawnLayer`) to `renderer.scene_color_format()`, while keeping
     post-resolve swapchain passes (`arms`, `weapons`, `ui`, `overlay`, `capture`) on `self.format`.

### Verification

- **Static & record checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit & synthetic GPU tests (`ow-host`, JDK 21 on `PATH`):**
  - `cargo test -p ow-host --locked -j 8`: `442 passed; 0 failed; 51 ignored` (0 warnings).
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 render::tests postprocess::tests terrain_draw::tests bsp_draw::tests vfx::tests anim::pawns::tests::pawns_are_depth_tested_inside_the_scene_pass --skip sanctuary_spawn_frustum_culling_and_state_dedup_report`:
    `15 passed; 0 failed` (0 `wgpu` validation errors), covering HDR bloom halo vs no-bloom, reverse-Z SSAO
    concave crevice darkening vs flat-plane neutrality, desaturation grading, 256x16 3D LUT channel-swap lookup,
    multi-size dynamic viewport resize, and all existing scene/terrain/BSP/VFX/pawn GPU tests.
- **Installed-game Sanctuary checks (release build under `tools/ue_lock.ps1`, NVIDIA GeForce RTX 5070 Ti Vulkan):**
  - Decoded Sanctuary post-process settings (`lighting::tests::sanctuary_decodes_post_process_and_height_fog_height`):
    - Active global source: `Sanctuary_P:TheWorld.PersistentLevel.WorldInfo_2` (`b_unbound=true`, `priority=0.0`),
      `enable_bloom=true`, `bloom_scale=0.5`, `bloom_threshold=1.0`, `bloom_tint=[1.0, 1.0, 1.0]`,
      `tonemapper_scale=1.5`, `desaturation=0.0`, `shadows=[0.025, 0.025, 0.025]`,
      `mid_tones=[1.1, 1.0, 1.0]`, `high_lights=[1.0, 1.0, 1.0]`, `color_grading_lut=None` (plus 4 bounded
      local `PostProcessVolume` actors decoded across `Sanctuary_P` and `Sanctuary_Light`).
    - Decoded `HeightFog.height = 8014.5215` uu (`density=0.000007`, `start=5000`, `ext=10000000`).
  - `ow-host --slice-gate --windowed`: `14/14` links `ok` (`notyet 0, error 0`), `step share X = 14.000/14 = 100.0%`,
    `1512` frames presented, `0` skipped, `1880` draw calls, `ui_wgpu=true`, `758` UI compositor frames, `0` `wgpu`
    validation errors.
  - `ow-host --map Sanctuary_P --frames 35 --size 1280x720 --screenshot local/vp1_sanctuary_hdr.png`:
    `35` frames presented, `0` skipped, median `16.700 ms`, `0` `wgpu` errors; visual inspection of
    `local/vp1_sanctuary_hdr.png` confirmed natural warm Pandora sunlight without clipped white walls, vivid blue
    sky with zero ink/SSAO artifacts, soft bloom glow on Scooter's marquee bulbs and streetlamp, and subtle SSAO
    crevice grounding under curbs, vehicles, and building bases.
  - Uncapped 1080p timing check (`--map Sanctuary_P --frames 120 --no-vsync --size 1920x1080`):
    `120` frames presented, `0` skipped, median `2.111 ms` (p95 `2.498 ms`, min `0.917 ms`).
- **Real-game parity:** Not run in the original game on this lane.

### UNVERIFIED Items

- All host post-processing parameters and shaders in `crates/ow-host/src/postprocess.rs` (pre-tonemap exposure
  calibration `DEFAULT_HDR_EXPOSURE_GAIN` / `DEFAULT_SKY_EXPOSURE_GAIN`, soft-knee bloom threshold/scale clamps,
  separable 9-tap quarter-res Gaussian bloom kernel, paired reverse-Z SSAO radius/range/strength constants, fitted
  ACES filmic tone curve, display-gamma `Scene_Shadows` / `Scene_MidTones` / `Scene_HighLights` /
  `Scene_Desaturation` and 256x16 3D LUT sampling, and comic ink weights) are **UNVERIFIED** clean-room host visual
  approximations and await comparison against live `Borderlands2.exe` captures.
- `PostProcessVolume` brush bounds are not decoded; only unbound `PostProcessVolume`s and
  `WorldInfo.DefaultPostProcessSettings` affect global rendering (**UNVERIFIED**).
