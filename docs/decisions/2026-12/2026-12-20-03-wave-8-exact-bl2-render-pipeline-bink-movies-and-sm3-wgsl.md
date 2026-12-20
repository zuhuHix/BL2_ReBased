## 2026-12-20: Wave 8 — Exact BL2 Render Pipeline, Real `.bik` Movies & Loading Screens, and Runtime D3D9 SM3 → WGSL Compiler

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

After Wave 7 (`919fa781a`), side-by-side comparison against live `Borderlands2.exe` still showed clear structural divergence across lighting, comic ink, post-process tone/bloom, Scaleform HUD outline darkness, Sanctuary decals, startup intros, and map loading screens. Guessing shader constants against flattened 8-bit PNGs could not converge on exact parity.

Three steps resolved the bottleneck:
1. **Pass-by-pass live ground truth (`ORACLE-LIVE-3`)**: Captured 26 HUD-less, weapon-less, frozen-time `1280×720` pass PNGs (`final`, `nooutline`, `nopost`, `nofog_nopost`, `nodshadow_nofog_nopost`, `nodecals`) across `ref_01..ref_05` plus bright/dark isolated Scaleform HUD matte pairs (`hud_over_bright.png`, `hud_over_dark.png`).
2. **Own-words exact mathematical specifications (`RE-PIXEL-A` & `RE-PIXEL-B`)**: Extracted exact UE3/BL2 pipeline math from cooked packages, shader caches, and local executable analysis (kept strictly under ignored `local/analysis/`).
3. **Maintainer tool & architecture approvals (`AGENTS.md` Rule 6)**: Approved (a) external local **RenderDoc** (outside the repo, `.rdc` captures strictly under ignored `local/analysis/`), (b) external local **FFmpeg** CLI subprocess (`THIRD_PARTY.md`, zero linking / zero new Cargo crates) for real `.bik` playback, and (c) a clean-room pure-Rust **runtime D3D9 SM3 → WGSL shader compiler** reading the player's own installed BL2 shader caches at runtime.

## Decision

Land Wave 8 (`W8-1`–`W8-6`) together with `NEXT-1` (real `.bik` playback & authentic BL2 loading screens) and `NEXT-2` (clean-room runtime D3D9 SM3 → WGSL compiler) with zero new Cargo crate dependencies and zero edits to `Cargo.toml`, `Cargo.lock`, `LICENSE`, `src/`, `crates/ow-container/`, or `crates/ow-package/`:

1. **Exact `WillowOutline` Comic Ink & Exact `UberPostProcess` (`W8-1`: `ink.rs`, `postprocess.rs`, `postprocess/tests.rs`)**:
   - Replace invented multi-signal ink heuristics and `0.2432` floor lift with BL2's depth-only 8-tap Sobel (`HDiag=5.0, HAxis=2.0, VDiag=1.2, VAxis=1.2, TexelOffset=2.0`, resolution scaling, world `smoothstep(0.10, 1.00, g)` reaching exact `0.0` jet black with `244/255` alpha cutoff) applied **pre-fog** (`PreFogInkPass` / `set_ink_applied_pre_fog`).
   - Implement exact `UberPostProcess` (`1.0` Bloom gain + `bloom_screen_blend_threshold`, pre-tonemap quadratic `Vignette_Gray`, dynamic `Tonemapper_Customizable`, exact analytic `FLUTBlender`), removing invented exposure multipliers and post-LUT S-curves.
2. **Exact Non-sRGB Scaleform HUD Compositing & Subtitle Ring (`W8-2`: `gpu.rs`, `ui.rs`, `play/ui_layer.rs`, `hud_movie.rs`)**:
   - Composite Scaleform HUD onto a companion non-sRGB `TextureView` (`D3DRS_SRGBWRITEENABLE = FALSE` / `WillowHUDGFxMovie_4.bEnableGammaCorrection = False`) with automatic scratch-bridge fallback for offscreen targets lacking `view_formats`, plus `HUD.swf` dark outer glow lift and an 8-direction opaque jet-black subtitle stroke ring.
3. **Exact 2-Texture ToD Lightmap, Pure Phong BRDF, Classic `HeightFog`, Pre-Fog `EdgeApply`, `Mat_SkyTimeOfDay_Master` & `DebugPassMode` (`W8-3` + `W8-6`: `render.rs`, `lighting.rs`, `daynight.rs`, `terrain_draw.rs`)**:
   - Replace 3-basis RNM / Schlick Fresnel / `0.36` SDR shoulder approximations with BL2's 2-texture ToD directional lightmap (`LM0 + LM1 * D_tod` + lightmap specular), quadratic `SkyLight`, pure unnormalized Phong, SDF `ShadowMap2D`, and directional sun shadow maps on both static meshes and terrain.
   - Implement classic `HeightFog` (`bEnabled` actor-explicit filtering, disjoint slabs, sharp ceiling, `ExtinctionDistance` forcing `T = 0`, `1/ln(2)` inscattering), exact `RenderDPG` pre-fog `EdgeApply` ordering, `Mat_SkyTimeOfDay_Master` + 3D `BorealisMesh`, and `DebugPassMode::{Final, NoOutline, NoPost, NoFogNoPost, NoDShadowNoFogNoPost}` + `set_decals_enabled`.
4. **Exact Master Materials, `ShadowMap1D` Extraction & Sanctuary `BLEND_Modulate` Decals (`W8-4` + `W8-6`: `material.rs`, `draw.rs`, `lightmap.rs`)**:
   - Implement exact `Master_World` (zero specular across sampled MSMs, 3-zone stacked `p_Masks` `sw_Colorize`, `sw_VertexPaint` gating), `Master_Rocks` (`sw_EnableSnowOnTop` sharp slope `25/100` + `WaterHqNoise_Gray`, zero specular), `Master_IglooWalls` (`3 * IceBlocks_Dif * Snow_Dif`), and pure `(0,0,0)` `Master_Black`.
   - Decode `ShadowMap1D` exports + `SdfShadowParameters` (`ShadowExponent`, `PenumbraSize`) and pack 1D sun shadows into vertex data; unlock Sanctuary `BLEND_Modulate` / `BLEND_Translucent` decals with per-material channel transforms.
5. **Automated Pass-by-Pass `ORACLE-LIVE-3` Parity Scoreboard (`W8-5` + `W8-6`: `tests/twin_camera_parity_e2e.rs`)**:
   - Evaluate all 26 world pass PNGs + 2 HUD matte references with `dLuma`, `LumaMAE`, `RgbMAE`, `SkyChr`, `SSIM`, `BlkCorr`, `InkIoU`, `InkP5`, `ShdRat`, and HUD border `p5`.
6. **Real Bink 1 `.bik` Video/Audio Playback & Authentic BL2 Loading Screens (`NEXT-1`: `THIRD_PARTY.md`, `bink_video.rs`, `startup_intro.rs`, `loading_screen.rs`, `angel_vog.rs`, `main.rs`, `app.rs`, `lib.rs`)**:
   - Record external-tool provenance entries for `FFmpeg` (external CLI subprocess) and `RenderDoc` (`1.47`) in `THIRD_PARTY.md`.
   - Stream Bink 1 `.bik` video + stereo PCM audio via external local `ffmpeg` (strictly tracking & stopping only our own spawned child PID, cleanly rejecting Bink 2 `KB2*`, skipping cleanly if `ffmpeg` is absent).
   - Remove all fake procedural WGSL splash cards, the fake procedural digistruct tunnel, and 5×7 pixel-font `Overlay` loading panels; play real `2K_logo.bik` -> `Gearbox_logo.bik` -> `NVidia.bik`, real looping `Loading.bik` + `LT_<Map>_SF.upk` 16:9 art, and real `$WillowBody`/`$WillowCompact` vector fonts rasterized from `Startup.upk` (`UI_FontsEn.FontsEn`), and fix the `main.rs` ↔ `app.rs` silent fallback bug.
7. **Clean-Room Runtime D3D9 SM3 → WGSL Shader Compiler (`NEXT-2`: `sm3_wgsl.rs`, `tests/sm3_wgsl_real_install.rs`, `lib.rs`)**:
   - Pure-Rust D3D9 `vs_3_0` / `ps_3_0` bytecode decoder + Naga-valid WGSL generator + UE3 `RefShaderCache` / `GlobalShaderCache` / `FMaterialShaderMap` / `CTAB` `FShaderParameterMap` extractor + `OWSM3W01` binary disk cache, compiling user-installed BL2 shaders locally at runtime with zero Gearbox shader bytes in the repository.

## Verified vs `UNVERIFIED`

- **Verified against `ORACLE-LIVE-3` captures, cooked packages, and real-install GPU tests**:
  - `ORACLE-LIVE-3` 5-shot `final` parity improved across every metric over Wave 7 (`919fa781a`): `RgbMAE` `0.1864 -> 0.1487` (`-20.2%`), `LumaMAE` `0.2152 -> 0.1389` (`-35.5%` vs W8 pre-wiring), `SSIM` `0.4754 -> 0.5191`, `BlkCorr` `0.5937 -> 0.7152` (`SouthernShelf_P` `0.8880`), `InkIoU` `0.1288 -> 0.1728`, `InkP5` `34.0 -> 11.8/255` (jet-black ink `< 18`), Sanctuary `ShdRat` `6.95/7.06` & `nodecals` delta `+0.0024` matching BL2 `+0.0024`.
  - Real-install WGPU Scaleform HUD non-sRGB compositing: `xpbar` `p1/p5` over bright sky `27.3/31.6 -> 9.5/14.9` (real BL2 `6.3/11.4`), `lv_digits` `p1` `31.7 -> 0.0` (real BL2 `0.0`).
  - `NEXT-1` visual proof: 6 real-install `1280×720` GPU PNGs inspected (`2K_logo.bik`, `Gearbox_logo.bik`, `Loading.bik`, `LT_Glacial_P_SF.upk`, `LT_Sanctuary_P_SF.upk`, Bink 1 live VoG ECHO).
  - `NEXT-2` real-install shader corpus: `1,665 / 1,665` (`100.00%`: `542` VS + `1,123` PS across `GlobalShaderCache` + `RefShaderCache` + 100% linked materials in `Glacial_P` `136/136`, `SouthernShelf_P` `176/176`, `Sanctuary_P` `142/142`) decoded, translated to WGSL, and validated through headless `wgpu`/Naga with zero errors in `990 ms`.
- **`UNVERIFIED` in the running game (`Borderlands2.exe`)**:
  - Residual scene lighting deltas (`Glacial_P` `ref_03` `Mat_FrozenLake` / `D_tod`, `Sanctuary_P` `DominantLightmassBrightness` `B_lm=1.0`, `SouthernShelf_P` shadowed rock contrast), loading-screen tip placement/timing, Bink 2 (`KB2j`) UHD Angel videos (cleanly rejected with `UnsupportedBink2`), and runtime execution equivalence of SM3-translated WGSL pipelines remain `UNVERIFIED` until checked against live `Borderlands2.exe` / RenderDoc captures.
