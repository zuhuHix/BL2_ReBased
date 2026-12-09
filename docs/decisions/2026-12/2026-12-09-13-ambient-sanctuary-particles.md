## 2026-12-09: Ambient Sanctuary particles from placed `Engine.Emitter` actors and HDR dust/steam/smoke (VP5)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP5` (`lane/vp5-ambient-sanctuary-particles` from `origin/main` `732db4ada`).

### Scope

Brings Sanctuary alive with subtle atmospheric particles driven by real placed `Engine.Emitter` actors read directly from the loaded `.upk` level packages plus a camera-local field of sunlit Pandora dust motes, rendered inside `ow-host`'s existing HDR `Rgba16Float` VFX pass before post-process bloom and tonemapping.

Files touched:
- `crates/ow-host/src/ambient_vfx.rs` (new)
- `crates/ow-host/src/vfx.rs`, `crates/ow-host/src/vfx/tests.rs`
- `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/tests.rs`
- `crates/ow-host/src/lib.rs` (exports `pub mod ambient_vfx;`)
- `crates/ow-host/src/main.rs` (3-line `--play` startup hook calling `AmbientVfxState::from_scene_excluding`, logging its one-line summary, and attaching it to `PlayDrawer`)
- `docs/decisions/2026-12/2026-12-09-13-ambient-sanctuary-particles.md` (this record)

No edits were made to `postprocess.rs`, `ink.rs`, `render.rs`, `material.rs`, `lighting.rs`, `crates/ow-assets/` (keeping `scene.rs` exclusion census tests untouched), `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, or `src/`.

### What changed

1. **Read-Only `Engine.Emitter` Discovery & Deterministic Ambient Simulation (`crates/ow-host/src/ambient_vfx.rs`):**
   - Scans `TheWorld.PersistentLevel.Emitter_*` actors of class `Engine.Emitter` directly from `defs.packages().get(level.package)` (the same read-only package walk used by `lighting.rs`), reading `Location`, `Rotation`, `DrawScale`, `DrawScale3D`, `bHidden`, and the owned `ParticleSystemComponent`'s `Template`, `bAutoActivate`, `HiddenGame`, `Translation`, `Scale`, and `Scale3D`.
   - Respects `bHidden`, `HiddenGame`, `bAutoActivate`, and landed excluded sublevels (`Sanctuary_Outer`), and explicitly rejects one-shot explosion, gore, combat impact, and scripted liftoff templates.
   - Deterministically classifies active ambient templates into five clean-room kinds (`SteamVent`, `ChimneySmoke`, `ElectricSpark`, `HologramBeam`, `AmbientDust`) with strict spatial and count caps (`MAX_AMBIENT_EMITTERS = 64`, `MAX_AMBIENT_QUADS = 512`).
   - Adds a deterministic, world-space toroidally wrapped camera-local field of `AMBIENT_DUST_MOTE_COUNT = 48` warm sunlit Pandora dust motes floating gently within `150..900 uu` of the player eye (fading smoothly inside `150..260 uu` and beyond `720..900 uu` so they never obstruct vision).
   - Evaluates cyclic phase-driven particle trajectories with zero per-frame heap growth beyond the bounded quad list, finite-float guards on all positions/scales/dt, and deterministic back-to-front sorting of alpha-blended steam/smoke wisps.

2. **HDR Alpha-Blended Volumetric Smoke/Steam & Additive Ambient Pipelines (`crates/ow-host/src/vfx.rs`):**
   - Extended `VfxRenderer` (targeting `SCENE_HDR_FORMAT` `Rgba16Float` or 8-bit RGBA/BGRA with reverse-Z `Depth32Float` testing and depth-write OFF) with an alpha-blended `alpha_quad_pipeline` (`SrcAlpha` / `OneMinusSrcAlpha`) for soft volumetric steam and smoke wisps alongside the existing additive `quad_pipeline`.
   - Added three clean-room procedural WGSL quad shapes (`SHAPE_SMOKE_WISP`, `SHAPE_DUST_MOTE`, `SHAPE_HOLO_WISP`) with procedural billow cloud noise, feathered radial edges, and HDR emissive intensity for sparks, sunlit dust motes, and hologram wisps so bright particles naturally catch VP1 HDR bloom while steam/smoke stay below bloom threshold.
   - Pre-allocated dedicated `MAX_AMBIENT_QUADS = 512` alpha and additive vertex buffers in `VfxRenderer::new` (zero per-frame GPU buffer reallocation) while keeping `MAX_VFX_QUADS = 1024`, `build_vfx_vertices`, `VfxRenderer::update`, and all existing combat/loot/Phaselock visuals untouched.

3. **Live `--play` Render-Side Wiring (`crates/ow-host/src/play.rs`, `crates/ow-host/src/main.rs`):**
   - Loads `AmbientVfxState::from_scene_excluding(&defs, &scene, &excluded_levels)` once during `--play` startup and logs its concise one-line summary (`ambient vfx: <N> emitters (<steam> steam, <smoke> smoke, <spark> sparks, <holo> holo, <dust> dust) + <motes> dust motes`).
   - Steps `AmbientVfxState` deterministically with clamped `dt <= 0.25 s` inside `PlayDrawer::snapshot` alongside `self.vfx_state.step(...)`, strictly outside `PlayWorld` simulation ticks so `--walk` exact digest (`fd6551c9598c8ec7`) and `--slice-gate` stay bit-identical.
   - Uploads and renders ambient particles via `VfxRenderer::update_with_ambient` inside the HDR scene render pass (including screenshot captures).

### Real Sanctuary `Engine.Emitter` discovery (installed packages)

Against the installed `Sanctuary_P` and its streamed sublevels (excluding `Sanctuary_Outer` for landed play):
- Total `Engine.Emitter` actors discovered in landed sublevels: `134` (`82` `bAutoActivate=false`, `0` hidden, `10` unclassified/non-ambient skipped, `42` active ambient emitters; `54` additional emitters in `Sanctuary_Outer` all had `bAutoActivate=false`).
- Active ambient breakdown (`ambient vfx: 42 emitters (12 steam, 9 smoke, 11 sparks, 1 holo, 9 dust) + 48 dust motes`):
  - `SteamVent` (`12`): `5x Part_SewerSteam`, `5x Part_HeaterSteam`, `2x Part_VentSteam_Large`
  - `ChimneySmoke` (`9`): `9x Part_SmokeStack`
  - `ElectricSpark` (`11`): `8x Part_SparkShowerGenericLoop`, `2x Part_ElectricFence_Fizzle`, `1x Part_BeaconSparks`
  - `HologramBeam` (`1`): `1x Part_DomeTop`
  - `AmbientDust` (`9`): `4x Part_DustFallingTrickle`, `2x Part_AmbientDust`, `2x Part_CarCrusherDust`, `1x Blowing_Trash_Orbit_Part`
- Sampled at Sanctuary plaza `(8424, 632, 3850)`: `49` alpha wisps + `45` additive quads (`94 / 512` quads).

### Verification and status

All emitter-to-kind classification rules, spawn cadences, trajectories, colours, sizes, and procedural WGSL particle visuals are clean-room host approximations and remain **UNVERIFIED** against Borderlands 2's Cascade particle systems and running game (`AGENTS.md` rule 7).

- **Automated tests (Windows, Temurin JDK 21.0.13+9, `--locked -j 8`):**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `cargo test -p ow-host --locked -j 8`: `457 passed; 0 failed; 56 ignored` (`0 warnings`).
  - `cargo test -p ow-host --locked -j 8 --lib vfx::tests -- --ignored --test-threads=1 --nocapture`: `3 passed; 0 failed` (`ambient_vfx::tests::sanctuary_discovers_real_ambient_emitters_and_produces_bounded_quads`, `vfx::tests::offscreen_wgpu_vfx_renders_ambient_alpha_steam_and_hdr_additive_particles` targeting both `Rgba16Float` and `Rgba8UnormSrgb`, and `vfx::tests::offscreen_wgpu_vfx_renders_tracer_muzzle_sparks_and_phaselock_orb`; `0` `wgpu` validation errors).
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD` and `python tools/leak_gate.py --strict --range origin/main..HEAD`: verified clean on the committed branch.
- **Real-game parity:** not run (`UNVERIFIED` in the running game).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were untouched).
