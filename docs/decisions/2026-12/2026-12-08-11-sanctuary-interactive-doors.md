## 2026-12-08: Interactive Sanctuary doors with dynamic placement transforms and collision toggling (I1-SANCTUARY-DOORS)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `I1-SANCTUARY-DOORS` (based on `origin/main` `8fd9256d9`, branch `lane/i1-sanctuary-doors`).

### Scope

Makes Sanctuary's placed `Engine.InterpActor` doors interactive in `ow-host --play`: players see a Borderlands-style `[E] Open ...` / `[E] Close ...` lower-center prompt when aiming within `350 uu` (`PLAYER_INTERACTION_DISTANCE`), press `E` to smoothly open or close the door in-place on the GPU without reallocating buffers, walk straight through opened doorways as their collision source toggles off, and emit `DoorAudioCue` events over `Snapshot` for Track 2 audio integration.

Owned files changed:
- `crates/ow-assets/src/movement/collide.rs`, `crates/ow-assets/src/movement/level.rs`, `crates/ow-assets/src/movement/tests.rs`
- `crates/ow-host/src/draw.rs`, `crates/ow-host/src/draw/tests.rs`
- `crates/ow-host/src/render.rs`, `crates/ow-host/src/render/tests.rs`
- `crates/ow-host/src/doors.rs`, `crates/ow-host/src/doors/tests.rs`, `crates/ow-host/src/lib.rs`
- `crates/ow-host/src/sim.rs`, `crates/ow-host/src/overlay.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/sync_tests.rs`, `crates/ow-host/src/main.rs`, `crates/ow-host/src/slice_gate/windowed.rs`, `crates/ow-host/src/anim/pawns/tests.rs`
- `docs/decisions/2026-12/2026-12-08-11-sanctuary-interactive-doors.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `src/`, `crates/ow-container/`, or `crates/ow-package/`.

### What changed

1. **Dynamic collision source toggling (`crates/ow-assets/src/movement/collide.rs`, `level.rs`):**
   - Added `disabled_sources: DetSet<u32>` (default empty) and `set_source_enabled(source: u32, enabled: bool)` / `is_source_enabled(source: u32) -> bool` / `disabled_source_count()` on `CollisionWorld`. When empty, `CollisionWorld::trace` skips the lookup completely, keeping `--walk` and all existing traces bit-identical.
   - Exposed `placement_sources: DetMap<ExportKey, u32>` plus `placement_source(&self, key: &ExportKey) -> Option<u32>` and `LevelCollision::from_world` on `LevelCollision`, recording the `Brush::source` tag assigned to every placement that contributed collision brushes.

2. **Zero-reallocation GPU placement transform updates (`crates/ow-host/src/draw.rs`, `render.rs`):**
   - Added `DrawPlan::dynamic_placements: DetMap<ExportKey, Vec<DynamicInstanceRef>>` recording batch/instance indices for dynamic-capable placements (`Engine.InterpActor` and `WillowGame.WillowInteractiveObject`), plus `normal_matrix_from_cols` delegating directly to `draw::normal_matrix`.
   - Added `wgpu::BufferUsages::COPY_DST` to `SceneRenderer`'s instance buffer, tracked each uploaded dynamic slot's byte offset, `(light_ok, shadow_ok)` flags, `Instance` template, and post-sort `GpuBatch` index, and added `SceneRenderer::update_placement_transform(&mut self, queue: &wgpu::Queue, key: &ExportKey, world_matrix: [[f32; 4]; 4]) -> usize` issuing targeted `queue.write_buffer` updates with zero GPU buffer reallocation.

3. **Interactive door controller (`crates/ow-host/src/doors.rs`, `doors/tests.rs`):**
   - Discovers visible `Engine.InterpActor` doors by mesh/path keywords (`door`, `gate`, `hatch`, `shutter`, `vault`, `garage`, `rollup`), excluding giant sky/ship/bridge/windmill/fan/sign/light movers and bounding world extents to `40..=900 uu` (**UNVERIFIED** host stand-in).
   - Infers hinged 90-degree swing around the hinge edge (reusing UE3's near-origin edge pivot when present), vertical slide (88% local up-axis span for garages/shutters/hatches), or lateral slide (88% width span for sliding cell bars), animated with smoothstep easing over `0.85 s` (**UNVERIFIED** host stand-in).
   - Performs ray-vs-AABB and narrow-cone aim queries from player eye within `350 uu` (`ow_mission::interactive::PLAYER_INTERACTION_DISTANCE`), toggles `Closed`/`Opening`/`Open`/`Closing` on `E`, disables collision at `progress >= 0.35`, and re-enables collision below `0.35` only when the player's cylinder does not overlap the closed doorway bounds (**UNVERIFIED** host stand-in).
   - Emits `DoorTransformUpdate` and `DoorAudioCue::{Open, Close}` across `Snapshot`.

4. **Play loop and `[E]` prompt wiring (`crates/ow-host/src/sim.rs`, `play.rs`, `overlay.rs`, `main.rs`):**
   - Added `door_updates`, `door_audio_cues`, and `interact_prompt` (merging aimed door prompt and `hud.target_prompt`) to `Snapshot` while keeping `Snapshot: Send`.
   - Wired `DoorsState` into `PlayWorld` (updating aim, handling `E`, stepping animation, toggling `CollisionWorld` sources) and flushed `door_updates` into `SceneRenderer::update_placement_transform` in `PlayDrawer::encode` and `PlayDrawer::shoot`.
   - Added `overlay::rects_interact_prompt` to render a crisp Borderlands-style amber-keycap `[E]` prompt banner in lower-center screen alongside Ruffle `UI_HUD.HUD` without hiding `UI_HUD`.
   - Wired `DoorsState::from_scene(&scene, &collision)` into windowed `ow-host --play` in `main.rs`, leaving `--walk`, `--slice-gate`, and `ParityMode::Reference` unchanged.

### Verification and status

Every door classification heuristic, swing/slide travel formula, `0.85 s` travel duration, `0.35` collision toggle threshold, overlap guard, and prompt banner layout remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run on this lane; `AGENTS.md` rule 7).

- **Automated workspace shape check (`python tests/crate_edges_test.py`):** `20 passed; 0 failed` (`OK`).
- **Automated unit tests (`cargo test -p ow-assets -p ow-host --locked -j 8`, Windows, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`):**
  - `ow-assets`: `140 passed; 0 failed; 4 ignored` (including collision source disable/re-enable and mover walk-through test).
  - `ow-host`: `375 passed; 0 failed; 38 ignored` (including `DrawPlan` dynamic slot tracking, `DoorsState` discovery/aim/animation/player-overlap safety, `overlay::rects_interact_prompt`, and `PlayWorld` end-to-end door prompt + open + walk-through test).
- **Automated GPU test (`cargo test -p ow-host --locked -j 8 --lib render::tests::update_placement_transform_moves_dynamic_instance_without_reallocating -- --ignored`):**
  - `1 passed; 0 failed` (`0` `wgpu` validation errors).
- **Automated real-install Sanctuary door test (`cargo test -p ow-host --locked -j 8 --lib doors::tests::sanctuary_real_install_doors_discover_and_animate -- --ignored`):**
  - `1 passed; 0 failed` (`117` `Engine.InterpActor` placements inspected across `Sanctuary_P` and streamed levels; `7` interactive doors discovered — 1 Vault Door, 2 Garage Doors, 2 Bandit Doors, 1 Generic Door, and 1 Sliding Cell Gate — all 7 mapped to collision sources and animated open and closed with finite transforms).
- **Leak and decision checks:**
  - `python tools/decisions_index.py --check --baseline origin/main`: clean.
  - `python tools/leak_gate.py --range origin/main..HEAD`: clean.
- **Visual and real-game parity:** not verified in the running game (`UNVERIFIED`).

### Sensitive files touched

None.
