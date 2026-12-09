## 2026-12-09: Per-batch reverse-Z frustum culling and GPU render-state batching

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P2` (`lane/p2-frustum-culling-and-draw-batching`).

### Scope

Adds per-batch and per-blended-instance world-space AABB frustum culling (for `wgpu` reverse-Z infinite and finite
perspective projections) together with render-state batch sorting and render-pass state deduplication in
`crates/ow-host/src/draw.rs` and `crates/ow-host/src/render.rs`, with minimal `Batch` bounds wiring in
`crates/ow-host/src/sanctuary_pillar.rs` and `crates/ow-host/src/anim/pawns/tests.rs`.

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, `crates/ow-host/src/app.rs`, `crates/ow-host/src/play/ui_layer.rs`,
`crates/ow-host/src/gpu.rs`, `crates/ow-host/src/main.rs`, `crates/ow-host/src/render.rs` texture upload helpers
(`upload_rgba`), `crates/ow-assets/*`, or `ParityMode::Reference` behaviour.

### What Changed

1. **Per-batch world-space AABB computation and render-state sorting (`crates/ow-host/src/draw.rs`,
   `crates/ow-host/src/sanctuary_pillar.rs`):**
   - Added `MeshData::local_bounds()` returning the finite local-space AABB `(min, max)` over finite vertex positions
     (ignoring non-finite vertices; `None` if empty or no finite vertex).
   - Added `transform_aabb`, `union_aabb`, and `instances_world_bounds`, transforming all 8 corners of a mesh's local
     AABB through each instance's 4x4 `Mat4` world matrix and unioning them (returning `None` if any input or
     transformed coordinate is non-finite).
   - Added `pub bounds: Option<([f32; 3], [f32; 3])>` and `Batch::new` on `Batch`:
     - Sky batches (`slot.sky.is_some()`) and batches containing any dynamic placement (`Engine.InterpActor` /
       `WillowGame.WillowInteractiveObject`) are marked `bounds: None` (uncullable).
     - `SanctuaryPillar::append_to_draw_plan` populates each pillar batch's `bounds` from `self.world_aabb`.
   - Sorted `DrawPlan::batches` by `(two_sided, mirrored, blend_rank, material, lighting, mesh, section)` prior to
     building `batch_indices` / `dynamic_placements`, preserving exact `DynamicInstanceRef` indices.

2. **Reverse-Z infinite perspective Gribb-Hartmann frustum culling (`crates/ow-host/src/render.rs`):**
   - Added pure `Frustum::from_view_proj(&Mat4)` and `Frustum::intersects_aabb(min, max)` using `f64` plane dot
     products and the positive-vertex (`p-vertex`) half-space test against `wgpu` clip-space planes:
     - Left `r3 + r0 >= 0`, Right `r3 - r0 >= 0`, Bottom `r3 + r1 >= 0`, Top `r3 - r1 >= 0`,
       Near (reverse-Z `z <= w`) `r3 - r2 >= 0`, Far (`z >= 0`) `r2 >= 0` (exact zero-normal no-op under
       `perspective_reverse_z_infinite`; active under finite `perspective_reverse_z`).
     - Safety guard: non-finite `view_proj`, non-finite or inverted AABB coordinates, or zero-normal planes never cull.
   - `SceneRenderer::new` enforces `bounds: None` for sky batches and any batch referenced in `plan.dynamic_placements`,
     and precomputes per-instance world AABBs (`instance_bounds`) for non-dynamic blended batches.
   - `SceneRenderer::update_placement_transform` clears `batch.bounds = None` (and clears the instance's
     `instance_bounds` entry) whenever a dynamic door or interactive container moves, preventing stale culling.
   - `SceneRenderer::encode_with` culls off-screen opaque/masked batches via `batch.bounds`, and culls off-screen
     blended batches (whole-batch first, then per-instance) before back-to-front sorting.

3. **GPU render-state sorting and deduplication (`crates/ow-host/src/render.rs`):**
   - `SceneRenderer::new` sorts `GpuBatch` entries by
     `(pass, two_sided, mirrored, material, lighting, mesh, section)` before mapping `plan_to_gpu_batch` for dynamic
     instances, grouping all draws within each pass by pipeline, material bind group, lighting bind group, and mesh.
   - `Bound` in `SceneRenderer::encode_with` deduplicates `set_pipeline`, `set_bind_group(1, ...)` (resolved material),
     `set_bind_group(2, ...)` (resolved lighting), `set_vertex_buffer(2, ...)` (independently tracked `vertex_light`
     so switching between texture-lightmapped batches does not rebind `zero_light`), and `set_vertex_buffer(0, ...)` /
     `set_index_buffer(...)`.
   - Exposed `last_visible_draws()`, `last_culled_draws()`, `last_visible_blended()`, `last_culled_blended()`, and
     `last_state_binds()` (`StateBindStats`) on `SceneRenderer`, keeping `draw_calls()` and `blended_instances()`
     unchanged for existing reporting and slice-gate diagnostics.

### Verification

- **Static & record checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit & synthetic GPU tests (`ow-host`):**
  - `cargo test -p ow-host --locked -j 8`: `431 passed; 0 failed; 48 ignored` (0 compiler warnings), including new unit
    tests for `MeshData::local_bounds`, `DrawPlan` world AABBs, sky/dynamic uncullable policy, state-sorted batch order
    with dynamic indices, and `Frustum::from_view_proj` / `intersects_aabb` across `perspective_reverse_z_infinite`,
    `perspective_reverse_z`, camera transforms, edge straddling, and non-finite guards.
  - `cargo test -p ow-host --locked -- --ignored --skip sanctuary_spawn render::tests`: `9 passed; 0 failed` (0 `wgpu`
    validation errors), including GPU offscreen culling, dynamic transform preservation, and state bind deduplication.
- **Installed-game Sanctuary checks (release build under `tools/ue_lock.ps1`, NVIDIA GeForce RTX 5070 Ti Vulkan):**
  - `sanctuary_spawn_frustum_culling_and_state_dedup_report` (1280x720, 0 `wgpu` validation errors):
    - `WillowCoopPlayerStart_0` (`[655.6, -6348.9, 2900.0]`, yaw `8192`, edge-of-map overview looking across town):
      `1684/1874` opaque/sky visible (`190` culled, `10.1%`; `52` uncullable = sky + dynamic batches),
      `36/36` blended visible, `pipeline_binds: 9`, `material_binds: 367`, `lighting_binds: 1389`,
      `vertex_light_binds: 492`, `mesh_binds: 931`.
    - `WillowCoopPlayerStart_0` turned 180 deg away: `245/1874` opaque/sky visible (`1629` culled, `86.9%`),
      `6/36` blended visible (`30` culled, `83.3%`), `pipeline_binds: 7`, `material_binds: 118`,
      `lighting_binds: 176`, `vertex_light_binds: 14`, `mesh_binds: 199`.
    - Sanctuary central plaza (`[8424.0, 632.0, 700.0]`, yaw `0`, typical in-town street view):
      `387/1874` opaque/sky visible (`1487` culled, `79.3%`), `7/36` blended visible (`29` culled, `80.6%`),
      `pipeline_binds: 6`, `material_binds: 164`, `lighting_binds: 298`, `vertex_light_binds: 113`,
      `mesh_binds: 249`.
  - `ow-host --map Sanctuary_P --frames 30 --size 1280x720`: `30` frames presented, `0` skipped, `1874` total
    instanced batches, `36` blended instances, median frame interval `18.704 ms`, `0` errors.
  - `ow-host --slice-gate --windowed`: `14/14` links `ok` (`notyet 0, error 0`), `step share X = 14.000/14 = 100.0%`,
    `1326` frames presented, `0` skipped, `ui_wgpu=true`, `0` `wgpu` validation errors.
- **Real-game parity:** Not run in the original game on this lane (host renderer optimization only).

### UNVERIFIED Items

- Host renderer culling granularity (per-batch AABB union for instanced static meshes, per-instance AABB for blended
  draws, uncullable fallback for sky and dynamic batches) and render-state sort order are clean-room `ow-host`
  optimizations, **UNVERIFIED** against UE3's own `FSceneView` / `FPrimitiveSceneInfo` occlusion and frustum culling
  behaviour in `Borderlands2.exe`.
