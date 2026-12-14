## 2026-12-14: Terrain default DrawScale3D (256 uu) and snow/ice material parity

AI-assisted (Antigravity / Gemini 4 Neon). Lane `SNOW-TERRAIN-PARITY` (`lane/snow-terrain-material-parity`).

### Problem and empirical diagnosis

Inspecting the installed `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P` packages revealed three independent causes for the dark blue-grey floor at `Glacial_P` spawn and missing white snow across snow maps:

1. **Missing `Default__Terrain` `DrawScale3D = [256.0, 256.0, 256.0]` inheritance (primary root cause):**
   - `crates/ow-assets/src/terrain.rs::parse_actor_transform` defaulted an omitted `DrawScale3D` tag to `[1.0, 1.0, 1.0]`, and `crates/ow-assets/src/scene.rs::decode_terrains_excluding` ignored `TerrainActor::pose` (which already carried CDO-inherited `DrawScale3D` from `ObjectSpace`).
   - On `Glacial_P`, **6 of 8 terrains** (`Glacial_P:Terrain_0`, `Terrain_2`, `Terrain_6`, `Glacial_Dynamic:Terrain_0`, `Terrain_4`, `Glacial_Tundra:Terrain_5`) omit `DrawScale3D` and were shrunk **256×** in X/Y/Z into 35–100 uu squares far below the playable floor. On `SouthernShelf_P`, **15 of 17 terrains** omit `DrawScale3D` and were shrunk 256×. (`Sanctuary_P` 8/8 and `Ice_P` 12/12 happened to serialize explicit non-256 `DrawScale3D` overrides, hiding the bug on Sanctuary.)
   - Specifically, `Glacial_P:TheWorld.PersistentLevel.Terrain_6` failed `validate_component_bounds` at `[1, 1, 1]` and vanished from spawn `(44189.78, 31179.51, 7755.00)`, exposing the dark blue-grey `Prop_Glacier.Meshes.IcePlate` (`Prop_Glacier.Materials.Mat_FrozenLake`, `Prop_Glacier.Textures.FrozenLake`, mean sRGB `(87.2, 117.2, 124.9)`) at `z = 7472..7583` underneath. With `[256.0, 256.0, 256.0]`, `Terrain_6` matches cooked `TerrainComponent` root bounds to `0.0` uu error, spans `[29888..50368, 27264..41088, 7136..8366]`, and sits directly underfoot at spawn `(44190, 31180)` at `z = 7672.0` (200 uu above `IcePlate`) with 100% weight on `Env_Ice.Materials.Mat_SolidSnow2` (`Prop_Terrain.Textures.Snow_Dif`).
   - With `DEFAULT_DRAW_SCALE3D = [256.0, 256.0, 256.0]`, all **8/8** `Glacial_P` terrains and **17/17** `SouthernShelf_P` terrains pass `validate_component_bounds` with `0.0` uu error (max `0.0024` uu on rotated terrains).

2. **Cooked base `Engine.Material` terrain layers omitted untagged-tail diffuse discovery in `ow-assets::terrain`:**
   - `crates/ow-assets/src/terrain.rs::resolve_material_diffuse` only inspected `TextureParameterValues` and `Expressions`, leaving almost every cooked `Engine.Material` terrain layer (`Mat_SolidSnow2`, `Mat_PatchySnow`, `Mat_SolidSnow`, `Mat_DirtySnow`, `Mat_ColdGrass`, `Mat_SlateGravel`, `Mat_SnowSandRock`, `Mat_TraveledPath`, `Mat_Junk`) with `diffuse_texture_path: None` prior to host-side `MaterialLibrary::prepare_terrain_textures`.

3. **Unresolved snow/igloo fallbacks and ignored `sw_EnableSnowOnTop` static switches:**
   - `Prop_Igloo.Materials.Master_IglooWalls` (145 instances in `Glacial_P`) and `Master_IglooWallsNoGlow` (162 instances) fell through multi-`_Dif` primary selection to dark cyan `Prop_Skybox.MoveMe.Ice_Dif` (mean sRGB `(18.0, 114.3, 186.6)`) instead of `Prop_Igloo.Textures.IceBlocks_Dif` (mean sRGB `(175.5, 175.4, 175.5)`). `Prop_Icicles.Materials.Mat_IciclesNoglow` (17 instances) and `Env_Glacial.Materials.Mat_GlacierLightEmissiveVertexPaintLight` likewise picked `Ice_Dif` instead of `SnowDrift_01_Dif` and `GlacierFront_Dif`.
   - `MaterialLibrary` decoded `MaterialInstanceConstant` static permutation tails (`decode_mic_static_parameters`) for component masks but discarded `switches`. Across `Glacial_P`, `SouthernShelf_P`, and `Ice_P`, snow-coated `Master_World` / `Master_Rocks` instances explicitly set `sw_EnableSnowOnTop = true` (23 materials in `Glacial_P`, 70+ across `SouthernShelf_P` and `Ice_P`, with per-material `p_SnowColor` and `p_SnowAmount.z`), whereas non-snow instances set `sw_EnableSnowOnTop = false` (110 materials in `Glacial_P`).

### What changed

1. **`crates/ow-assets/src/terrain.rs` and `crates/ow-assets/src/scene.rs`:**
   - Added `DEFAULT_DRAW_SCALE3D = [256.0, 256.0, 256.0]` for `TerrainActorTransform::default()` and `parse_actor_transform` when `DrawScale3D` is omitted.
   - Updated `Scene::decode_terrains_excluding` to apply CDO-inherited `TerrainActor::pose` when finite so both visual `TerrainMesh`es and `ow-assets::movement` terrain collision receive exact world transforms.
   - Extended `resolve_material_diffuse` with cooked untagged-tail fallback via the existing `crate::scene::cooked_texture_references` reader, preferring non-secondary `_Dif`/`_Diff` `Texture2D` entries.
2. **`crates/ow-host/src/material.rs`:**
   - Added `INSPECTED_COLOR_FALLBACKS` entries for `Master_IglooWalls`, `Master_IglooWallsNoGlow`, `Mat_IciclesNoglow`, `Mati_Glacier3x`, `Mat_GlacierLightEmissiveVertexPaintLight`, `Env_IceCanyon.TMats.Mat_PatchySnow`, and `Prop_Skybox.MoveMe.Mat_PatchySnow`.
   - Preserved decoded leaf-to-parent `static_switches` on `MaterialInfo` (`MaterialInfo::static_switch`).
   - Added `resolve_snow_overlay` producing `snow_overlay: [f32; 4]` strictly gated on `sw_EnableSnowOnTop = true` (using cooked `p_SnowColor` and `p_SnowAmount.z`) or empirically inspected snow-capped glacier/ice-rock bases carrying `Snow_Dif`/`SnowDrift_01_Dif` in `cooked_textures`; all other materials emit `[0.0; 4]`.
3. **`crates/ow-host/src/draw.rs` and `crates/ow-host/src/render.rs`:**
   - Forwarded `snow_overlay` on `MaterialSlot`, expanded `Material` uniform from 96 to 112 bytes (`MATERIAL_BYTES = 112`), and applied a data-driven world-up snow top-coating blend in `fs_main` strictly when `material.snow.w > 0.0` (zero effect when `0.0`).
4. **Tests:**
   - Added synthetic unit tests in `crates/ow-assets/src/terrain/tests.rs`, `crates/ow-host/src/material/tests.rs`, and `crates/ow-host/src/render/tests.rs`.

### Verification and status

- **Automated synthetic checks (Windows, Temurin JDK `21.0.13+9`, 0 warnings):**
  - `cargo test -p ow-assets terrain --quiet`: **9 passed / 0 failed / 0 ignored**
  - `cargo test -p ow-assets --quiet`: **214 passed / 0 failed / 23 ignored**
  - `cargo test -p ow-host terrain_draw --quiet`: **2 passed / 0 failed / 1 ignored**
  - `cargo test -p ow-host material --quiet`: **39 passed / 0 failed / 2 ignored**
  - `cargo test -p ow-host render --quiet`: **44 passed / 0 failed / 36 ignored** (includes live GPU WGSL compile & render test)
  - `cargo test -p ow-host --quiet`: **1,035 passed / 0 failed / 106 ignored** (lib) + **5 passed / 0 failed** (bin)
  - `cargo test --workspace --quiet`: **6,330 passed / 0 failed / 163 ignored** (48 suites)
  - `python tests/crate_edges_test.py`: **21/21 OK**
  - `python tools/verify_packages.py --reader target/debug/ow-package.exe`: **9/9 core packages, 3,339/3,339 class bodies exact**
  - `ctest`: not run (`build/` absent in this worktree; no C++ files modified)
- **Installed-package host checks (Windows BL2 install):**
  - `outdoor_maps_readiness_census_on_installed_game`: **1 passed / 0 failed** (`SouthernShelf_P`: 17/17 terrains, `Walking` at `z = 6343.8`; `Ice_P`: 12/12 terrains, `Walking` at `z = -600.5`; `Glacial_P`: 8/8 terrains, `Walking` at `z = 7752.0` on `Terrain_6`).
  - Cooked `TerrainComponent` root-bounds oracle: **8/8** `Glacial_P` terrains and **17/17** `SouthernShelf_P` terrains match within `<= 0.0024` uu (`0.0` uu on all axis-aligned terrains).
- **UNVERIFIED:**
  - All host visual rules (`INSPECTED_COLOR_FALLBACKS`, `SNOW_OVERLAY_BASE_LINEAR`, world-up snow threshold/drift/specular blend, and cooked-tail diffuse selection) and full runtime `Engine.Terrain` transform semantics remain **UNVERIFIED** in the running `Borderlands2.exe` (no real-game `bl-sdk` session was run).
