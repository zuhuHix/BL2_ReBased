## 2026-12-30: Truth-first copying pipeline, global SM3 post runtime, cooked particles, and ow-host modularization

AI-assisted (Antigravity / Gemini 4 Neon). Maintainer approved executing all four optimization phases to cut
feature-porting iteration counts across BL2_ReBased (`AGENTS.md` Rules 1–11 respected throughout; zero game payloads
tracked; zero new third-party Cargo crates).

### Summary of changes

1. **Phase 1 — Instant local Truth Index & Copying Playbook:**
   - Added `tools/bl2_truth.py` (+ synthetic `tests/bl2_truth_test.py`) to build a strictly gitignored local
     SQLite + FTS5 index (`local/analysis/bl2_truth.db`, refusing any tracked output path) covering UnrealScript
     functions (`research/script_disasm.py`), 32-bit class/struct field layouts (`tools/ghidra/class_layout.py`,
     checked against the `Core.Object == 0x3C` oracle), registered natives (`natives.tsv` / `gnatives.tsv`), Scaleform
     SWF clip trees/coordinates/labels/AS2 strings, and `GlobalShaderCache-PC-D3D-SM3.bin` CTAB register tables.
   - Upgraded `tools/ghidra/OwNativeQuery.java`'s `virtual:` resolver with prefixed UTF-16+2 lookup (`A`/`U`/`F`
     class prefixes) and bounded constructor-chain traversal (depth <= 3) for Actor/Object classes.
   - Added `docs/COPYING_PLAYBOOK.md` and global skill `bl2-copy-feature` codifying the 4-stage truth-first workflow.

2. **Phase 2 — RenderDoc layer isolation, Universal Feature Recorder & Parity Oracle:**
   - Upgraded `tools/renderdoc_capture_dxvk.ps1` with `-IsolateVulkanLayers` (default on) to isolate
     `VK_LAYER_RENDERDOC_Capture` from competing 32-bit implicit overlays (`SteamOverlayVulkanLayer`,
     `SteamFossilizeVulkanLayer`, `EOSOverlay`) without modifying the Windows registry, plus conservative DXVK flags.
   - Added `tools/rdc_dump.py` (clean-room RenderDoc `.rdc` inspector), `tools/real_game/record_feature.ps1` +
     `tools/real_game/scripts/feature_recorder.py` (universal save-protected `bl-sdk` synchronized timeline + pass
     recorder), and `tools/parity_oracle.py` (+ synthetic `tests/parity_oracle_test.py`) computing full-frame SSIM/MAD,
     named region-crop diffs, 3-panel error heatmaps, JSONL timeline diffs, and `--live-tune` camera configs.

3. **Phase 3 — Generic UE3/BL2 interpreters (copy the interpreter, not the content):**
   - Added `crates/ow-assets/src/particle.rs`: pure-Rust cooked `ParticleSystem` & `RawDistribution*` baked lookup-table
     decoder (`research/particle_system.py` layout).
   - Added `crates/ow-host/src/global_sm3.rs`: fullscreen-triangle adapter VS + `wgpu::RenderPipeline` runtime bridge
     for `GlobalShaderCache-PC-D3D-SM3.bin` post-process shaders (`TExponentialHeightFogPixelShader`,
     `FOneLayerFogPixelShader`, `FFourLayerFogPixelShader`, `FEdgeDetectionPostProcessBlendPixelShader`,
     `FForegroundEdgeDetectionPostProcessBlendPixelShader`, `FUberPostProcessBlendPixelShader0000`,
     `FLUTBlenderPixelShader`).
   - Added `crates/ow-host/src/cooked_particles.rs` (deterministic Cascade emitter simulator) and
     `crates/ow-host/src/gfx_vm_bridge.rs` (generic Ruffle `ExternalInterface` <-> `ow-vm` dispatcher).

4. **Phase 4 — `ow-host` test-binary consolidation & crate extraction (`Cargo.toml` touched):**
   - Consolidated 244 standalone top-level `crates/ow-host/tests/wave*_e2e.rs` (211) and `first_hour_*_e2e.rs` (33)
     integration test binaries into 5 grouped suites (`wave_early_e2e`, `wave_mid_e2e`, `wave_late_e2e`,
     `wave_polish_e2e`, `first_hour_e2e`), cutting `ow-host` integration binaries from 273 to 34 while keeping every
     test intact, and added a guardrail in `tests/crate_edges_test.py` refusing new standalone top-level wave/first-hour
     test binaries.
   - Extracted pure-Rust zero-third-party crates `crates/ow-sm3` (D3D9 SM3 -> WGSL compiler & shader cache parsers) and
     `crates/ow-live-tune` (`--live-tune` hot-reload dev engine) out of `ow-host` with re-exports in
     `crates/ow-host/src/lib.rs`, updating `Cargo.toml`, `crates/ow-host/Cargo.toml`, `crates/README.md`, and
     `tests/crate_edges_test.py` (workspace grows from 22 to 24 crates; zero new third-party crates).

### Verification status

- Synthetic unit tests (`tests/bl2_truth_test.py`, `tests/parity_oracle_test.py`, `tests/crate_edges_test.py`,
  `cargo test --workspace`), local package reader check (`tools/verify_packages.py`), local `ParticleSystem` decoding
  (`GD_Siren_Streaming_SF.upk`), and RTX 5070 Ti `GlobalShaderCache` `wgpu::RenderPipeline` compilation are automated
  and host-side checks only.
- Live `Borderlands2.exe` parity for `GlobalSm3PostRuntime`, `CookedParticleRuntime`, `GfxVmBridge`, RenderDoc DXVK
  Vulkan-layer isolation, and `record_feature.ps1` remains **`UNVERIFIED`** until confirmed against the running game.
