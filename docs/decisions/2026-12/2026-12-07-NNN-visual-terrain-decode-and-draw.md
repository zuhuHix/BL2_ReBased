## 2026-12-07: UE3 terrain decoder in ow-assets and wgpu multi-layer terrain renderer in ow-host (V2-TERRAIN-RENDER)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `V2-TERRAIN-RENDER` (Track V: Sanctuary Visuals Polish, Wave 1 on
`origin/main` `2942dd271`).

### Scope

Ports `tools/terrain_decode.py` and the terrain mesh/layer assembly logic of `tools/prepare_terrain.py` (including
cooked `WeightedMaterials` per-layer weightmaps from decision `2026-09-22-03`) into `crates/ow-assets/src/terrain.rs`,
and adds a self-contained `wgpu 30.0.1` terrain mesh and 4-layer blend renderer in `crates/ow-host/src/terrain_draw.rs`
ready for Wave 2 (`V4`) to wire into the scene pass.

Owned files only:
- `crates/ow-assets/src/terrain.rs`
- `crates/ow-assets/src/terrain/tests.rs`
- `crates/ow-assets/src/lib.rs` (+1 line `pub mod terrain;` right after `pub mod skeletal_lods;`)
- `crates/ow-host/src/terrain_draw.rs`
- `crates/ow-host/src/terrain_draw/tests.rs`
- `crates/ow-host/src/lib.rs` (+1 line `pub mod terrain_draw;` right after `pub mod ui;`)
- `docs/decisions/2026-12/2026-12-07-NNN-visual-terrain-decode-and-draw.md`

No edits were made to `crates/ow-assets/src/scene.rs`, `crates/ow-host/src/material.rs`, `draw.rs`, `render.rs`,
`play.rs`, `main.rs`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, or `src/`.

### What changed

- `crates/ow-assets/src/terrain.rs` (+ `crates/ow-assets/src/terrain/tests.rs`):
  - Added `TerrainArrayTyper`, `TerrainError`, `DecodedTerrain`, `DecodedAlphaMaps`, `DecodedWeightedMaterials`,
    `DecodedComponent`, `DecodedComponentGeometry`, `ResolvedTerrainLayer`, `TerrainMaterialInfo`,
    `TerrainUvMapping`, `TerrainLayerInfo`, `TerrainVertex`, `TerrainMesh`, and `WeightSource`.
  - `decode_terrain` reads `Engine.Terrain` tagged properties from actor prefix 26 (`NumPatchesX`/`NumPatchesY` with
    optional `NumVerticesX`/`NumVerticesY` corroboration, `WeightmapTesselationLevel`, `Location`, `Rotation`,
    `DrawScale`, `DrawScale3D`, `Layers`, `TerrainComponents`), then validates and decodes the untagged `u16` height
    grid (`local Z = (sample - 32768) / 128`, row-major +X/+Y), `InfoData` hole and diagonal-flip bytes, optional
    per-layer `AlphaMaps`, and optional cooked `WeightedMaterials` + `WeightedTextureMaps` arrays.
  - `decode_terrain_component`, `decode_component_geometry`, `validate_component_bounds`, `validate_leaf_coverage`,
    `validate_component_tiling`, and `verify_weightmap_bytes` port the component bounds-tree, vertex/index-strip,
    leaf-coverage, tiling, and `PF_G8` byte-equality checks with strict bounds and finite-float checks and zero panics.
  - `resolve_terrain_layers` and `resolve_terrain_layers_with` resolve `TerrainLayerSetup`, `TerrainMaterial`
    (`MappingScale`, `MappingPanU`, `MappingPanV`, `MappingRotation`, axis-aligned `LocalToMapping`), and diffuse
    texture references across same-package or cross-package `MaterialInterface` chains.
  - `build_terrain_mesh`, `build_component_mesh`, and `decode_terrain_mesh` emit indexed UE3 world-space triangle
    meshes (`position`, finite-difference world-space `normal`, base patch `uv`, up to 4 normalized `layer_weights`,
    `layer_indices`, world bounds, and skipped hole cell/triangle counts) wound counter-clockwise in NDC to match
    `ow-host`'s `FRONT_FACE = FrontFace::Ccw`.
  - Added 5 synthetic unit tests covering heightmap/transform/holes/normals/`WeightedMaterials` + `PF_G8` byte
    equality, top-4 layer selection + `AlphaMaps` / single-layer fallbacks, corrupt/truncated/oversized rejection,
    yaw-rotated bounds and component tiling, and cross-package `TerrainLayerSetup` resolution.
- `crates/ow-host/src/terrain_draw.rs` (+ `crates/ow-host/src/terrain_draw/tests.rs`):
  - Added `TerrainRenderer`, `TerrainCameraUniform`, `TerrainLightingUniform`, `TerrainDrawStats`, `TerrainDrawError`,
    and pure CPU packing helpers (`pack_terrain_vertices`, `pack_terrain_indices`, `pack_frame_uniforms`,
    `pack_layer_params`).
  - Matches `crate::render` on `wgpu 30.0.1`: reverse-Z `Depth32Float` with `CompareFunction::Greater`,
    `FRONT_FACE = FrontFace::Ccw` back-face culling, 8-bit RGBA/BGRA sRGB or linear targets (`capture_order`), and
    hemisphere sky + directional sun + exposure lighting plus optional linear distance fog.
  - Uploads per-mesh vertex/index buffers and 4 bound `texture_2d<f32>` diffuse layer textures (with mip-chain upload,
    path deduplication, and neutral snow/rock fallback textures `FALLBACK_LAYER_COLORS` when a diffuse texture is
    absent or fails to decode) plus per-layer UV scale/pan/rotation uniforms.
  - Clean public API (`TerrainRenderer::from_meshes`, `update_uniforms`, `draw`, `draw_prepared`, `capture`) for Wave 2
    `V4` integration inside `SceneRenderer::encode_with`.
  - Added 2 CPU packing/validation unit tests and 1 `#[ignore]` synthetic offscreen `wgpu` smoke test verifying
    two-layer weighted texture blending, reverse-Z depth, CCW winding with back-face culling, distance fog, and missing
    texture fallback with zero GPU validation errors.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, Rust `1.96.0`, base `origin/main` `2942dd271`):
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,423 passed / 0 failed / 61 ignored` across 48 test binaries (`ow-assets`: `97 passed / 0 failed / 2 ignored`, +5 new tests in `terrain::tests`; `ow-host`: `305 passed / 0 failed / 25 ignored`, +2 new CPU tests and +1 ignored offscreen GPU smoke test in `terrain_draw::tests`).
  - Synthetic offscreen GPU smoke test (`cargo test -p ow-host --locked -j 8 -- --ignored terrain_draw::tests`): `1 passed / 0 failed` (0 wgpu validation errors).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/decisions_index.py --check --baseline origin/main --at HEAD`: only the expected literal `NNN` placeholder notice (`2026-12-07-NNN-visual-terrain-decode-and-draw.md`, numbered by the hub on landing).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: `0 error(s), 0 warning(s), 0 baselined, 2 commit(s) scanned` (private names list not present on this checkout).
- Visual validation: synthetic 32x32 offscreen GPU blend + fog smoke test passed; installed Sanctuary visual validation
  was not run (heavy installed runs are owned by Runner R).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every decoded terrain visual rule
  here (`InfoData` flag semantics beyond strip corroboration, 4-layer weight normalization, per-layer UV
  scale/pan/rotation formulas, neutral snow/rock fallback textures, hemisphere sky + directional sun shading, linear
  distance fog, and back-face culling) remains **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`,
`crates/ow-package/`, and `src/` were not modified).
