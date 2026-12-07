## 2026-12-07: Rust UE3 BSP decoder and wgpu brush renderer (Track V3)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `V3-BSP-RENDER` (Track V: Sanctuary Visuals Polish, on `origin/main` `2942dd271`).

### Scope

Ports the project's observed UE3 BSP (`Engine.Model` and `Engine.ModelComponent`) decoder, polygon validator/triangulator, UV projector, and material batch builder from `tools/bsp_decode.py`, `tools/prepare_bsp.py`, and `tools/calibrate_bsp_uv.py` into `crates/ow-assets/src/bsp.rs`, and adds a self-contained `wgpu 30.0.1` BSP brush renderer in `crates/ow-host/src/bsp_draw.rs` so Wave 2 (`V4`) can render Sanctuary's BSP brush geometry alongside static meshes in `render.rs` / `play.rs`.

Owned files only:
- `crates/ow-assets/src/bsp.rs`
- `crates/ow-assets/src/bsp/tests.rs`
- `crates/ow-assets/src/lib.rs` (`+1` line: `pub mod bsp;` after `pub mod animation;`)
- `crates/ow-host/src/bsp_draw.rs`
- `crates/ow-host/src/bsp_draw/tests.rs`
- `crates/ow-host/src/lib.rs` (`+1` line: `pub mod bsp_draw;` after `pub mod lightmap;`)
- This decision file (`docs/decisions/2026-12/2026-12-07-NNN-visual-bsp-decode-and-draw.md`)

No edits were made to `crates/ow-assets/src/scene.rs`, `crates/ow-host/src/material.rs`, `draw.rs`, `render.rs`, `play.rs`, `main.rs`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, or `src/`.

### What changed

- `crates/ow-assets/src/bsp.rs`:
  - Implemented `decode_model`, `decode_model_native`, `decode_model_component`, `decode_component_native`, `validate_coverage`, `require_persistent_level_root`, `polygon_triangles`, `project_uv`, `build_surface_batches`, and `build_surface_batches_with_stats` with typed `BspError`.
  - Decodes `Engine.Model` pools (`Vectors`, `Points`, `Nodes`, `Surfs`, `Verts`), self-reference, surface normal and texture-axis (`Base`, `TextureU`, `TextureV`) references, `PolyFlags`, optional trailing `NumSharedSides`, and `Engine.ModelComponent` element/node membership and ordinal coverage.
  - Enforces strict bounds checks, `MAX_ITEMS`, finite-float validation, unit-plane checks, coplanarity (`PLANE_TOLERANCE = 0.02`), convexity, collinearity-tolerant fan triangulation, and zero unchecked indexing.
  - Projects UVs with `BspUvPolicy::SurfaceAxes` (default `DEFAULT_TEXEL_SCALE = 128.0`) or `BspUvPolicy::Planar128`, selectable `BspVOrientation` (`Same` default for direct top-down wgpu sampling, `Flip` matching `prepare_bsp.py` OBJ export), `PolyFlags` filtering (default skipping `PF_INVISIBLE | PF_FAKE_BACKDROP | PF_PORTAL`), and UE3/wgpu front-face triangle winding (`(a, c, b)` default so face cross products oppose the stored outward normal for `FrontFace::Ccw`).
  - Groups triangulated surfaces into deterministic first-seen `BspSurfaceBatch` records keyed by `(material_path, two_sided)` with `BspVertex { position, normal, uv }`.
- `crates/ow-host/src/bsp_draw.rs`:
  - Implemented `BspRenderer` on `wgpu 30.0.1` matching `crate::render` (`Depth32Float`, reverse-Z `CompareFunction::Greater`, `FrontFace::Ccw`, one-sided back-face culling and two-sided pipelines, 8-bit RGBA/BGRA sRGB or linear color targets).
  - Provides `BspRenderer::from_batches`, `BspRenderer::draw(&mut RenderPass, &BspCameraUniform, &BspLightingUniform)`, `BspRenderer::write_uniforms`, `BspRenderer::draw_bound`, and CPU-side validated packers (`pack_batch_buffers`, `pack_camera_uniform`, `pack_lighting_uniform`, `pack_material_uniform`, `usable_mip_chain`) with typed `BspDrawError`.
  - Supports per-material sRGB diffuse textures (with fallback neutral grey when absent or undecodable), optional linear tangent-space normal maps (reconstructed via screen-space cotangent frame in WGSL with safe fallback to geometric normal), linear RGB tint, sun directional light, hemisphere sky/ambient light, exposure, and linear distance fog.
  - Validates target format, all batch vertices/indices/buffer limits, and material parameters before creating GPU resources, and validates camera and lighting uniforms before uploading or drawing.
- `crates/ow-assets/src/bsp/tests.rs` and `crates/ow-host/src/bsp_draw/tests.rs`:
  - Added 9 synthetic unit tests in `ow-assets::bsp::tests` covering persistent-level root decode and coverage, non-root rejection, every-byte truncation rejection, corrupt prefix/stride/count/index rejection, plane/normal disagreement rejection, collinearity and non-convex polygon rejection, `PolyFlags` filtering and material grouping, UV policies/scales/orientations, and UE3 front-face winding.
  - Added 3 synthetic CPU unit tests plus 1 `#[ignore]` offscreen `wgpu` smoke test in `ow-host::bsp_draw::tests` covering vertex/index/uniform/mip-chain validation and offscreen GPU rendering (front-facing wall, back-face culling, two-sided neutral fallback, normal map binding, and distance fog with zero wgpu validation errors).

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `2942dd271`):
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,428 passed / 0 failed / 61 ignored` across 48 test suites (0 warnings), including 9 new `ow-assets::bsp::tests` and 3 new `ow-host::bsp_draw::tests` (+1 ignored GPU smoke test).
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo test -p ow-host --locked -j 8 -- --ignored bsp_draw::tests`: `1 passed / 0 failed` (`offscreen_wgpu_smoke_draws_front_wall_culls_back_and_applies_fog`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/decisions_index.py --check --baseline origin/main --at HEAD`: checked after commit (only literal `NNN` placeholder warning).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: checked after commit (0 errors, 0 warnings).
- Visual validation: synthetic offscreen 32x32 GPU smoke test only; no installed Sanctuary window run on this feature lane (heavy installed runs belong to Runner R).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). All decoded visual rules (`PolyFlags` bit masks, `DEFAULT_TEXEL_SCALE = 128.0`, UV V-orientation, optional `NumSharedSides`, opaque lighting blocks, host diffuse/normal-map/sun/sky/fog shader) remain **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
