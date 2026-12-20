## 2026-12-20: Wave 7 — Directional Sun Shadow Maps, Aurora/Sun Sky, BL2 Comic Ink, Emissives & Real-Time `--live-tune` Hot-Reload

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

Running an exact 1:1 Twin-Camera comparison (`ref_01.png..ref_05.png` from `ORACLE-LIVE-1` + `ORACLE-LIVE-2` captures against `ow_01.png..ow_05.png` on Wave 6 `e137d46c0`) exposed five concrete structural visual gaps:

1. **No real-time directional sun shadow maps**: Sanctuary's torn overhead tarp and awnings cast no shadows on walls (`ref_05.png` vs `ow_05.png`).
2. **Unrendered aurora/starfield & daytime sun sky**: `Glacial_P` lacked sweeping emerald-cyan aurora ribbons and pinpoint stars (`ref_01.png`), `SouthernShelf_P` lacked bright sunlit clouds/glare (`ref_04.png`), and Glacial snow/fog was washed too bright cyan-white (`dLuma = +0.0612` / `+0.2422`).
3. **Comic-ink & bloom calibration**: Grazing snow cliffs produced thick dark ink blobs while distant sky-bordering ribs retained heavy outlines (`ink.rs`), and emissive bloom lacked a wide soft halo (`postprocess.rs`).
4. **Per-mesh emissives, opening camera framing, Angel LED grid & HUD**: Claptrap lacked his HDR emerald-green antenna beacon (`ref_claptrap_shovel.png`, `ref_southernshelf_blind_claptrap.png`), `ClaptrapIntro` wake camera pitched `-28°..-35°` down at Maya's hands instead of framing Claptrap across the snow horizon, Angel used soft round dots rather than square LED-matrix pixels, and the opening HUD lacked the critical-health red warning triangle & pre-ECHO mission tracker suppression.
5. **Interactive co-working dev workflow**: Maintainer requested a real-time hot-reload test build (`--live-tune`) to adjust visuals and shaders live at 60 FPS without recompiling or restarting `ow-host`.

## Decision

Land Wave 7 across 6 disjoint lanes (`W7-1`–`W7-6`) with zero new crate dependencies and zero edits to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `src/`, `crates/ow-container/`, or `crates/ow-package/`:

1. **Real-Time Directional Sun Shadow Maps, Aurora/Star/Sun Sky & WGSL Hot-Reload (`W7-1`: `render.rs`, `lighting.rs`)**:
   - Add a pre-allocated `2048×2048` `Depth32Float` texel-snapped orthographic directional shadow map pass with opaque + alpha-cutout masked casters (`vs_shadow_masked`/`fs_shadow_masked`) and 3×3 PCF (`textureSampleCompareLevel`) coexisting with baked LightMaps while preserving cool sky-hemisphere shadow fill.
   - Render 2-layer emerald-cyan/violet Glacial aurora ribbons, pinpoint twilight starfield, and daytime sunlit cloud/sun-disc glare in `Pass::Sky` driven from decoded `DayNightCycle`/`DayNightExtendedCurves` (`SceneLights::initial_celestial_sky_for_map`).
   - Calibrate Glacial twilight fog/snow chromaticity, warm interior fire-barrel point light response, cool Southern Shelf rock shadows, and warm sunlit Sanctuary facades.
   - Add `LiveRenderOverrides` and crash-safe `SceneRenderer::reload_scene_shader_wgsl` (error-scoped, keeping previous working pipelines on compile error).
2. **Comic-Ink Grazing-Cliff Gating, 13-Tap Bloom & PostProcess Hot-Reload (`W7-2`: `ink.rs`, `postprocess.rs`)**:
   - Add zero-extra-fetch reverse-Z affine-plane opposing-pair convexity gating (`ink_grazing_gate`) suppressing grazing snow-cliff blobs while preserving 1–2 px silhouettes/corners, and tighten far sky-edge fade (`2,000..8,000 uu`).
   - Add knee-aware bloom threshold ramp, 13-tap wide Gaussian halo, shadow-cool / highlight-warm filmic contrast, `InkLiveOverrides`, `PostProcessLiveOverrides`, and crash-safe `PostProcessPass::reload_composite_shader_wgsl`.
3. **Claptrap Green Antenna Beacon, Skinned Emissives & World Material Parity (`W7-3`: `material.rs`, `anim/gpu.rs`, `story_actors.rs`)**:
   - Recalibrate Claptrap's antenna tip (`Bone_AntennaC`) to vivid HDR emerald-green emissive + additive flare active in both sighted and blind states, while keeping the cyan optical eye strictly off when blinded.
   - Guard all WGSL `pow()` bases in `anim/gpu.rs`, lift HDR emissive soft-knee thresholds (`1.6..8.0`), sharpen tangent-space normal relief & `Master_Creature` specular/crevice contrast, and fix `ow_02` igloo ice firelight absorption / snow-cap, `ow_04` cool-slate `GlacierRock` crevices, and `ow_05` warm-neutral `Master_Black` doorway / `sw_specular == Some(false)` matte walls / tempered road albedo.
4. **Opening Wake Camera Pitch, Angel Square-LED Core & HUD Parity (`W7-4`: `anim/arms.rs`, `angel_vog.rs`, `hud_movie.rs`, `overlay.rs`)**:
   - Soft-clamp `ClaptrapIntro` downward camera pitch (`horizon_limit_intro_camera_pitch`, `-5.5°` limit) so the wake-up frames Claptrap, shovel, green antenna, and aurora across the snow horizon while converging cleanly to zero.
   - Upgrade `ANGEL_VOG_SHADER` to crisp square LED-matrix pixels (`max(|x|, |y|)`) with white-cyan face core glow + `AngelVogLiveOverrides`.
   - Wire critical-health red warning triangle (`<= 25%` HP, `HUD.swf` `Sprite 629/628` frames `67..=99` + fallback overlay), pre-ECHO mission tracker gating (`set_mission_tracker_unlocked`), and thin `1.25 px` 4-direction subtitle stroke.
5. **Real-Time `--live-tune` Hot-Reload Dev Engine & `--camera` CLI (`W7-5`, `W7-6`: `live_tune.rs`, `lib.rs`, `args.rs`, `main.rs`, `play.rs`, `play/drawer.rs`, `play/ui_layer.rs`, `app.rs`)**:
   - Add pure-Rust, zero-dependency `LiveTuneSession` (`--live-tune` / `--live-tune-file <path>`, defaulting to `local/live_tune.json`) polling `mtime` every `>= 100 ms` with pre-read size caps (`256 KiB` JSON / `2 MiB` WGSL), malformed-JSON recovery, 35 live visual/lighting/shadow/sky/fog/ink/postprocess/Angel/viewmodel/time-of-day knobs, edge-triggered camera teleport, crash-safe live WGSL shader reload, and instant `F9` / `capture_now` PNG snapshot + atomic `local/live_tune_camera.json` telemetry dump.
   - Add `--camera <x,y,z,pitch,yaw,roll>` and `--camera-u16 <x,y,z,pitch_u16,yaw_u16,roll_u16>` CLI spawn overrides.

## Verified vs `UNVERIFIED`

- **Verified against exact Twin-Camera captures (`ORACLE-LIVE-1`/`ORACLE-LIVE-2`), cooked packages, and automated suites**:
  - Exact 1:1 Twin-Camera `ow_01..ow_05.png` vs `ref_01..ref_05.png` measurable improvements: `ref_01` (`Glacial_P` Spawn) `dLuma +0.0612 -> +0.0169`, `LumaMAE 0.0837 -> 0.0624`; `ref_02` (`Glacial_P` Cabinet) `dLuma +0.0442 -> +0.0243`; `ref_03` (`Glacial_P` KD Arena) `dLuma +0.2422 -> +0.1940`, `BlkCorr -0.2222 -> -0.0286`; `ref_04` (`SouthernShelf_P`) `SkyChroma 0.0705 -> 0.0287`, `SSIM 0.3978 -> 0.4217`, `BlkCorr 0.6064 -> 0.7006`; `ref_05` (`Sanctuary_P` Plaza) overhead torn tarp & roofline now cast sharp directional shadows matching `ref_05.png` (`BlkCorr 0.3497 -> 0.3627`).
  - Cooked `UI_HUD/HUD.swf` `Sprite 629/628` critical-health triangle mounting on frames `67..=99`, `Char_ClapTrap` `Bone_AntennaC`, and three-map material parity audits (`w7_3_real_install_three_map_material_parity_audit`).
  - No sensitive package/container parsing files or dependency manifests were touched.
- **`UNVERIFIED` in the running game (`Borderlands2.exe`)**:
  - All host visual shader approximations (directional shadow frustum/PCF/bias/LightMap coexistence, procedural aurora/starfield/sun glare, grazing convexity ink gating, 13-tap bloom & warm-cool contrast, Claptrap antenna HDR values, `ClaptrapIntro` `-5.5°` pitch soft-clamp, Angel square LED fill/core boost, `<= 25%` critical-health threshold, pre-ECHO mission tracker gate, and `--live-tune` host dev knobs/clamps) remain `UNVERIFIED` against internal engine code until confirmed in live gameplay.
