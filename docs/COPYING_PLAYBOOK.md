# BL2 Copying Playbook (Truth-First Clean-Room Workflow)

AI-assisted (Antigravity / Gemini 4 Neon). Companion to `AGENTS.md` and `docs/LANE_BRIEF.md`.

This playbook defines the standard 4-stage workflow for porting any Borderlands 2 feature into the
Rust engine (`crates/` and `ow-host`) with minimal rework iterations.

## Stage 1 — Truth Extraction First (No Rust Edits Yet)
Build or query the strictly-gitignored local Truth Index (`local/analysis/bl2_truth.db`):
```powershell
python tools/bl2_truth.py build
python tools/bl2_truth.py bundle <FeatureKeywords...>
python tools/bl2_truth.py script <Class.Function>
python tools/bl2_truth.py layout <ClassName> [--offset 0xNN]
python tools/bl2_truth.py native <Class.Function>
python tools/bl2_truth.py swf <MovieOrClip>
python tools/bl2_truth.py shader <GlobalShaderName>
```
- For unread native code: run `powershell -File tools/ghidra/run.ps1 -Query <query> -Callees 1 -ReadOnly`
  (now supports actor `RegisterClass` constructor-chain fallback in `virtual:<Class>:<hexOffset>`)
  and write an own-words note in `docs/verification/NATIVE_<area>.md`.
- For live runtime/visual captures (only when authorized): run `tools/real_game/record_feature.ps1`
  and/or `tools/renderdoc_capture_dxvk.ps1` + `python tools/rdc_dump.py`.

## Stage 2 — Copy the Interpreter, Not the Content
Prefer finishing generic UE3/BL2 subsystems over writing per-feature host stand-ins:
1. **Shaders & Post-Process:** Translate and run cooked `GlobalShaderCache` / `RefShaderCache` SM3
   bytecode through `sm3_wgsl.rs` / `sm3_runtime.rs` (`GlobalSm3PostRuntime`).
2. **Particles & VFX:** Render cooked `ParticleSystem` emitter templates (`vfx.rs` cooked emitter
   path) instead of hand-coding custom geometry per actor.
3. **Gameplay & Story:** Execute cooked `Main_Sequence` Kismet and `ow-vm` UnrealScript rather than
   adding parallel map-specific state machines or `wave*_glue.rs` Weak-keyed side channels.
4. **UI:** Drive real Scaleform SWF clips via `ow-ui` / Ruffle `ExternalInterface` ↔ `ow-vm` rather
   than hardcoding pixel coordinates.

## Stage 3 — Clean Implementation
- Place state directly on the canonical owner struct and delete superseded stand-ins.
- Never swallow asset/shader load errors with `let _ =`.
- Add synthetic tests to the grouped integration test suites under `crates/ow-host/tests/` rather
  than creating new standalone `wave*_e2e.rs` binaries.

## Stage 4 — Closed-Loop Oracle Diff & Gates
Before handing a build to the maintainer:
1. Run `python tools/parity_oracle.py compare --spec <real_dir> --actual <ow_dir> --out local/scratch/oracle`
   to measure per-pass SSIM, MAD, per-region crop ΔE, and state/timeline diffs, and visually inspect
   the side-by-side contact sheet and heatmap.
2. Run `cargo test --workspace`, `python tests/crate_edges_test.py`, `python tools/verify_packages.py`,
   `python tools/decisions_index.py --check --baseline origin/main`, and
   `python tools/leak_gate.py --range origin/main..HEAD`.
