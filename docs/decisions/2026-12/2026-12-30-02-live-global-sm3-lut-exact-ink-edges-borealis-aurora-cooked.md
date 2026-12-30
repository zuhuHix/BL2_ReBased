## 2026-12-30: Live global SM3 LUT, exact ink edges, Borealis aurora, cooked particles, and Glacial escort fixes

AI-assisted (Antigravity / Gemini 4 Neon). Applied the truth-first `$bl2-copy-feature` workflow to wire the Phase 3
interpreters live into `ow-host` and close measured visual and opening-stage parity gaps (`AGENTS.md` Rules 1–11
respected throughout; zero game payloads tracked; zero new third-party crates).

### Summary of changes

1. **Live GPU-baked `FLUTBlenderPixelShader<1>`, World DOF guard, and exact BL2 comic-ink edges
   (`crates/ow-host/src/global_sm3.rs`, `crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/render/renderer.rs`,
   `crates/ow-host/src/render/shaders.rs`):**
   - Targeted `GlobalSm3PassKind::LutBlender` specifically to `FLUTBlenderPixelShader<1>` (`wgpu::TextureFormat::Rgba8Unorm`),
     added `GlobalSm3Library::discover_default()` (process-cached via `OnceLock`), CTAB float4 packing helpers, and
     `GlobalSm3PostRuntime::encode_lut_blender_1(...)`.
   - Attached `GlobalSm3Library::discover_default()` automatically inside `SceneRenderer::new_with_gpu_textures` when
     SM3 shaders are enabled; `PostProcessPass` bakes a `256x16` `Rgba8Unorm` GPU LUT whenever `PostProcessSettings`
     changes and samples it directly in `fs_resolve` without double-grading.
   - Fixed `eval_world_dof_coc` (WGSL + CPU) and `effective_world_dof_active` to require
     `dof_focus_inner_radius > 1e-3 && dof_falloff_exponent > 1e-4`, eliminating far-blur smudge on crisp `Glacial_P`
     cliffs where `DOF_FocusInnerRadius == 0.0`.
   - Restored exact BL2 `FEdgeDetectionPostProcessBlendPixelShader` math in `EDGE_APPLY_SHADER` (`fs_edge_apply`),
     removing invented `3200 uu` far-discard, distance attenuation, and grazing gates that suppressed comic ink on
     mid/far silhouettes.

2. **Real 3D `BorealisMesh` Aurora Borealis on `Glacial_P` (`crates/ow-host/src/sm3_runtime.rs`):**
   - Respected UE3 `InterpTrackFloatMaterialParam` semantics: `DayNightCycle`'s `Auroura` track targets
     `MaterialInstanceConstant` (`Master_ArauraBorealis_INST`, e.g. `SouthernShelf_P`), not the base `Engine.Material`
     (`Common_Materials.Sky.Master_ArauraBorealis`, used on `Glacial_P` `BorealisMesh` with cooked default
     `p_EnableAurara = 1.0`). Added `Sm3BatchUniforms::aurora_matinee_target` and disabled backface culling when
     `key.is_borealis` is true so `Glacial_P`'s 3D emerald-green arching aurora ribbons render live while daytime
     `SouthernShelf_P` stays suppressed.

3. **Live cooked `ParticleSystem` runtime wired into `VfxState`, `PlayDrawer`, and map load
   (`crates/ow-host/src/cooked_particles.rs`, `crates/ow-host/src/vfx.rs`,
   `crates/ow-host/src/play/drawer/impl_play_drawer.rs`, `crates/ow-host/src/main.rs`):**
   - Embedded `CookedParticleRuntime` inside `VfxState` (initialized, cleared, checked in `is_empty`, stepped in
     `VfxState::step`), counted live cooked particles in `build_vfx_vertices_into`'s `quad_effects_total`, and emitted
     finite visible `CookedParticleQuad` billboards into the GPU VFX quad buffer (bounded by `MAX_VFX_QUADS`).
   - Added `cooked_particles::collect_placed_cooked_systems(...)`, `PlayDrawer::with_cooked_particles(...)`, and map-load
     wiring in `crates/ow-host/src/main.rs`, plus a real-install integration test decoding 72 cooked `ParticleSystem`
     templates from `Glacial_P.upk` and emitting 218 live GPU VFX quads.

4. **Opening-stage `Glacial_P` Claptrap escort soft-lock fixes
   (`crates/ow-host/src/early_campaign/controller.rs`, `crates/ow-host/src/early_campaign/glacial.rs`,
   `crates/ow-host/tests/glacial_opening_parity_real_install.rs`):**
   - Guarded the `1,100 uu` escort leash (`player_too_far`) with `!player_is_ahead_of_claptrap` so Claptrap never
     freezes behind a player who sprints ahead toward a destination while still pausing and beckoning when the player
     lingers behind.
   - Allowed `GlacialEscortStage::Signpost` to advance when the player is already waiting at the cooked `FrontDoor`
     trigger volume so sprinting past the signpost to Claptrap's Place Front Door never soft-locks the door scan.

### Verification status

- **Automated tests & gates:** `cargo build --workspace`, `cargo test --workspace --quiet -- --test-threads=1`,
  `python tests/crate_edges_test.py`, `python tools/verify_packages.py --reader target/debug/ow-package.exe`,
  `ctest --test-dir build -C Release --parallel 8 --output-on-failure`, `python tools/decisions_index.py --check --baseline origin/main`,
  and `python tools/leak_gate.py --staged` (host-side automated checks).
- **Host GPU / visual oracle (`ORACLE-LIVE-3` 5-shot `final` mean, RTX 5070 Ti; `UNVERIFIED` host diagnostics against
  recorded BL2 captures):**
  - `SSIM`: `0.6363` -> `0.6503` (`+0.0140`; `ref_01`: `0.7154` -> `0.7562` `+0.0408`, `dLuma = -0.0005`;
    26-image `parity_oracle.py` mean SSIM `0.6788`, `ref_01_final` `0.7852`).
  - `InkIoU`: `0.0741` -> `0.1586` (`2.14x`; `ref_04`: `0.3291` -> `0.4273`, `ref_05`: `0.1391` -> `0.2351`,
    `ref_03`: `0.0000` -> `0.0700` with `InkP5 = 0.0`).
  - `ShdRat(OW/R)`: `5.00/5.63` -> `5.22/5.63`.
- **Opening-stage host GPU & gameplay checks:** `menumap_exact_e2e` (`real_install_menumap_exact_three_png_proof`),
  `char_select_exact_e2e` (`char_select_exact_1_capture_three_real_install_proof_pngs`),
  `glacial_opening_parity_real_install`, `cooked_particles::tests::real_install_glacial_cooked_particles_decode_and_emit_vfx_quads`
  all pass; live GPU PNGs visually inspected. Live `Borderlands2.exe` parity remains `UNVERIFIED` where not directly
  confirmed in a live real-game session.
