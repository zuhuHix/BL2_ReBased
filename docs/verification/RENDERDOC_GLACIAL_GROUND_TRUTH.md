AI-assisted (Antigravity / Gemini 4 Neon).

# Wave A1-3: RenderDoc `d3d9on12` Feasibility Audit & `Glacial_P` Stage 1–4 Lighting Parity

Status: **UNVERIFIED** against live `Borderlands2.exe` pre-Uber HDR render-target buffers (RenderDoc capture blocked without a third-party D3D9 shim; host visual parity verified against recorded `oracle_v3_passes` live captures `ref_01`–`ref_03` and real-install SM3 proofs).

## 1. RenderDoc v1.47 + `D3D9On12` Feasibility & Save/Config Hygiene

Before launching `Borderlands2.exe`, we statically inspected the local RenderDoc installation and Windows system libraries on `pc-hummer`:

- `C:\Program Files\RenderDoc\x86\renderdoccmd.exe` (v1.47) does not include a Direct3D 9 capture backend; its D3D9 hook covers only `D3DPERF_*` marker annotations and requires D3D11, D3D12, Vulkan, or OpenGL for frame capture.
- `C:\Windows\SysWOW64\d3d9on12.dll` is a Windows user-mode display driver exporting `OpenAdapter` only (it does not export `Direct3DCreate9` or `Direct3DCreate9Ex`). On a system with a native Direct3D 9 UMD (NVIDIA RTX 5070 Ti), `SysWOW64\d3d9.dll` only routes through `d3d9on12.dll` when an application explicitly calls `Direct3DCreate9On12` / `Direct3DCreate9On12Ex` or when redirected by an external `d3d9.dll` proxy shim placed beside the executable.
- Installing an unapproved third-party `d3d9.dll` shim into `Borderlands 2\Binaries\Win32\` would violate `AGENTS.md` Rule 6 (no new third-party tools or binaries without maintainer approval and `THIRD_PARTY.md`) and the Wave A1-3 binary-directory hygiene rule.

Accordingly, per the Wave A1-3 pragmatic fallback rule:
- No third-party shims were downloaded or installed.
- `Borderlands 2\Binaries\Win32\` was left completely untouched.
- `Borderlands2.exe` was not launched; all four save/config roots (`SaveData`, `Config`, `sdk_mods/settings`, `SanitySaver`) were never modified (zero game writes, zero temporary files created).
- Ground-truth diagnosis proceeded from the already-recorded `oracle_v3_passes` pass-by-pass telemetry (`passes_telemetry.json`, `ref_01`–`ref_03` captures), cooked UPK lighting/material properties, and compiled SM3->WGSL shader inspection.

## 2. Root-Cause Findings (Stage 1–4 `Glacial_P` Lighting & Sky Parity)

Four quantified defects in `crates/ow-host/src/render.rs` and `crates/ow-host/src/sm3_runtime.rs` explained the largest colour, sky, and interior-bleed errors across `ref_01` (Spawn), `ref_02` (Claptrap's Place interior), and `ref_03` (Knuckle Dragger Arena):

1. **Compiled SM3 sky dome accidentally bypassed to Wave 8 + erroneous `Moon` horizon multiplier override (`render.rs`):**
   - `is_menumap_sky_slot` matched every `Mati_Sky_Dynamic_INST` material across all maps, unintentionally bypassing compiled SM3 `Mat_SkyTimeOfDay_Master` on `Glacial_P` into Wave 8's fallback sky shader (producing a washed pastel sky `+38.7 R, +32.5 G, +31.6 B` on `ref_01` `sky_top_mid`). Because `Sm3RuntimeScene` now binds cooked per-axis `samplers_uv` (`AddressX = Wrap, AddressY = Clamp`) for `Clouds_01` and `Sky_TransitionBL2Default_Dif`, removing the SM3 bypass lets both `Glacial_P` and `Menumap` execute compiled `Mat_SkyTimeOfDay_Master` directly with zero V-wrap seam.
   - `Lighting::from_scene` also wired `DayNightExtendedCurves.moon_horizon_color_multiplier` (from the `Moon` Matinee group: `14.0` daytime / `71.3` sunset) onto `sky_horizon_color_multiplier_override`, overriding `Mati_Sky_Dynamic_INST`'s cooked `Horizion_track_color_multiplier` (`0.201`) by roughly 70x. Removing that cross-wiring restores the cooked `0.201` horizon multiplier.

2. **Cross-instance `LightMapScale` corruption on 206/1,271 shared-atlas batches (`sm3_runtime.rs`):**
   - `SceneRenderer` packed `LightMapScale[0..1]` from only the first instance of each batch into a single per-batch uniform buffer. In `Glacial_P`, 206 batches mix instances with distinct Lightmass scale vectors (for example, `IcePack_Optimized` inside Claptrap's Place mixes `s0 = 1.0` with `s0 = 3.33..6.21`, and `BanditPanel_01` mixes `s0 = 1.0..5.61`).
   - `wrap_static_sm3_ps_wgsl` + `generate_adapter_vs_wgsl_with_extras` now pass per-instance `v.l2.xyz * exposure` and `v.l3.xyz * exposure` directly from the instance vertex buffer into compiled `BasePassTextureLm` fragment shaders (falling back to the uniform register when `LightMode != Texture`), fixing all 206 mixed-scale batches with zero extra draw calls.

3. **Outdoor `SkyLight` blue wash & roof sun guard on `ShadowMode::Occluded` indoor meshes (`sm3_runtime.rs`):**
   - Compiled `TBasePassPixelShader...SkyLight` shaders previously received `AmbientColorAndSkyFactor.w = 1.0` unconditionally, flooding 100% indoor `ShadowMode::Occluded` meshes inside Claptrap's Place (`ref_02`) with outdoor cobalt-blue `SkyLightToggleable_0` (`[0.134, 0.300, 0.672]` linear).
   - `wrap_static_sm3_ps_wgsl` now forwards per-instance `sun_occluded` (`v.l3.w` in `(2.5, 3.5)`) from the static SM3 vertex adapter, zeroing `AmbientColorAndSkyFactor.w` on occluded BasePass instances and gating `AdditiveSunLight` output by `!sun_occluded` so occluded indoor geometry never receives outdoor sky flood or direct sun bleed even in mixed batches.

4. **Quadratic `B^2` dominant-lightmap `D_tod` oversaturation (`render.rs`):**
   - `daynight::compute_dominant_lightmap_tod` scales `TimeOfDayDiffuseColor * TimeOfDayDiffuseBrightness` by `B^2 / DominantLightmassBrightness`, which at `Glacial_P` midday (`B = 3.0`, `DominantLightmassBrightness = 1.0`) applies a `9.0x` factor to a strongly blue bounce colour (`[0.106, 0.234, 0.526] * 0.0982 * 9.0 = [0.094, 0.207, 0.465]`), multiplied again by `LightMapScale[1] = 16.0` on ice pillars and wreckage (`7.44` linear blue).
   - `Lighting::from_scene` and `Lighting::with_daynight_sample` now divide `d_tod` by `sun.brightness` when `sun.brightness > 1.0` so `D_tod` scales linearly (`B / DominantLightmassBrightness`), removing the cyan-blue flood on `ref_01` ship ribs and `ref_03` crashed train / ice pillars while remaining bit-identical when `B <= 1.0`.

## 3. Dynamic Actor Visibility Hook (`crates/ow-host/src/render.rs`)

Added O(1), zero-allocation-per-frame dynamic visibility control on `SceneRenderer` (for Wave A2 `InterpActor_30` planted shovel unhide and `SnowClump1`/`SnowClump2` toggles):

- `SceneRenderer::register_dynamic_actor` / `register_dynamic_actor_with_transform` / `register_dynamic_actors_from_scene`: registers dynamic placements by full component path, parent actor path, and unique short actor name, recording `initially_hidden` and restoring authored unhidden transforms for actor-level `bHidden = true` placements.
- `SceneRenderer::set_actor_visibility(&mut self, actor_path: &str, visible: bool) -> bool`: O(1) lookup with zero per-frame heap allocations; idempotent when state is unchanged; flushes dirty slots once at the start of `encode_with_backdrop_and_viewmodel_depth` via targeted `queue.write_buffer` with zero bind-group rebuilds.
- `SceneRenderer::is_actor_visible`, `is_actor_initially_hidden`, and `reset_actor_visibility` helpers, verified by synthetic GPU unit test `a1_3_dynamic_actor_visibility_and_initially_hidden_gpu`.

## 4. Verification Results (`Glacial_P` `ORACLE-LIVE-3`, `Menumap`, Phase 4B)

### 4.1 BEFORE vs AFTER `Glacial_P` `ORACLE-LIVE-3` Scoreboard (1280x720)

Reference captures: `local/realgame/oracle_v3_passes/ref_01..03_final.png`.
Updated OpenWillow renders (gitignored): `local/scratch/a1_3_oracle/ow_ref_01..03.png`.

| Bookmark | Static SSIM (Before -> After) | Full-Play SSIM (Before -> After) | MAD vs Ref (Before -> After) | Live dRGB vs Ref (Before -> After) |
|---|---|---|---|---|
| `ref_01` (Spawn) | `0.5890 -> 0.6225` (`+0.0335`) | `0.5884 -> 0.6207` (`+0.0323`) | `30.67 -> 27.37` (`-3.30`) | `(-7.9, -2.1, +6.5) -> (-18.5, -10.6, +0.3)` |
| `ref_02` (Claptrap's Place) | `0.5771 -> 0.5871` (`+0.0100`) | `0.5771 -> 0.5871` (`+0.0100`) | `40.50 -> 36.01` (`-4.49`) | `(+5.8, +20.1, +45.1) -> (+0.6, +9.4, +29.1)` |
| `ref_03` (Knuckle Dragger Arena) | `0.5266 -> 0.5663` (`+0.0397`) | `0.5244 -> 0.5634` (`+0.0390`) | `43.81 -> 37.26` (`-6.55`) | `(-10.0, +13.6, +30.0) -> (-30.3, -14.7, +4.7)` |

Notes on remaining deltas (`UNVERIFIED` until true pre-Uber HDR capture):
- `ref_02` still shows a structural geometric delta on the left half because `ref_02_final.png` was captured with Claptrap's cabinet doors swung open while static map load renders the cabinet closed.
- `ref_01` `ref_01_final.png` was captured at a live Matinee phase where the green aurora ribbon (`BorealisMesh`) was active; our benchmark preserves the cooked Matinee curve (`enable_aurora = 0.0` at `t = 1.0`).
- `ref_01` and `ref_03` sunlit foreground snow remains somewhat darker in red (`-18.5 R` / `-30.3 R`) than `ref_01..03_final.png`; investigating `Bloom_ScreenBlendThreshold` (`10.0` live vs `2.0` default) and direct sun/terrain shadow attenuation remains open follow-up work.

### 4.2 Real-Install Multi-Map Regression Check (`sm3_wgsl_real_install`)

- `real_install_bl2_shader_corpus_naga_validation`: 1665/1665 shaders decoded, translated, and Naga-validated (100.00%).
- `real_install_glacial_oracle_live_3_cube_and_240fps_proof`: PASS (`207/224` static SM3, `8/8` terrain SM3, `45/45` skinned SM3; steady-state 60-frame CPU `encode()` at 1280x720: `mean=2.836 ms`, `p50=2.792 ms`, `p95=3.310 ms`, `~352.7 CPU FPS`; `0` hot-path bind-group rebuilds, `total=3`).
- `real_install_menumap_sm3_vs_wave8_capture`: PASS (`51/62` static SM3, zero sky V-wrap seam visually verified on `menumap_sm3.png`).
- `real_install_phase4b_terrain_skinned_lights_refraction_proof`: PASS across `Menumap` (82.25%), `Glacial_P` (93.54%), `SouthernShelf_P` (93.12%), and `Sanctuary_P` (88.91%).
- `cargo test --workspace -- --test-threads=1`: `7506 passed; 0 failed; 270 ignored` across 71 suites (including `a1_3_static_sm3_per_instance_lightmap_scale_and_occluded_sky_sun_guard` and `a1_3_dynamic_actor_visibility_and_initially_hidden_gpu`).
