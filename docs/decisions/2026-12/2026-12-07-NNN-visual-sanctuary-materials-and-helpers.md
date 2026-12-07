## 2026-12-07: Sanctuary visual helper exclusion, cooked texture registration, and material channel expansion

AI-assisted (Antigravity / Gemini 4 Neon). Lane `V1-WHITE-BOXES-AND-MATERIALS` (Track V: Sanctuary Visuals Polish,
Wave 1, on `origin/main` `2942dd2710b224781963fccf1e2a530fd392b866`).

### Scope

Ports `tools/prepare_level.py`'s helper-mesh visual hiding (`hidden_visual_mesh`), material fallback tables
(`REGULAR_DIFFUSE_FALLBACKS`, `INSPECTED_COLOR_FALLBACKS`, `glacier_primary_surface`,
`INSPECTED_SCENE_MATERIAL_RECIPES`, `INSPECTED_DIFFUSE_TINTS`, `INSPECTED_UNLIT_CONSTANT_COLORS`,
`INSPECTED_UNLIT_COLOR_MULTIPLIERS`, `INSPECTED_EMISSIVE_MULTIPLIERS`, and Sanctuary unassigned-section companion
policies), expanded channel aliases, deterministic multi-`_Dif` cooked fallback selection, cooked-only texture
registration in `ow-assets::scene`, and normal/emissive/tint channel extraction onto `MaterialInfo` and
`MaterialSlot` ready for Wave 2 (`V4-PBR-NORMALS-LIGHTS-FOG`).

Files touched:
- `crates/ow-assets/src/scene.rs` and `crates/ow-assets/src/scene/tests.rs`
- `crates/ow-host/src/material.rs` and `crates/ow-host/src/material/tests.rs`
- `crates/ow-host/src/draw.rs` and `crates/ow-host/src/draw/tests.rs`
- `crates/ow-host/src/render/tests.rs` (4-line update to the `fn slot(...)` test helper struct literal to initialize the
  new `MaterialSlot` fields; `crates/ow-host/src/render.rs` is untouched)
- this decision file (`docs/decisions/2026-12/2026-12-07-NNN-visual-sanctuary-materials-and-helpers.md`)

No edits were made to `crates/ow-assets/src/lib.rs`, `crates/ow-host/src/lib.rs`, `crates/ow-host/src/render.rs`,
`crates/ow-host/src/play.rs`, `crates/ow-host/src/main.rs`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`,
`docs/verification/GATES.md`, or `src/`.

### What changed

- **Cooked-only texture registration (`crates/ow-assets/src/scene.rs`):**
  - Added `cooked_texture_references` (the recorded 832/46 material untagged-tail prefix check from
    `tools/prepare_level.py`: two empty error/dependency arrays, header words, and bounds-checked texture reference
    count) and `Scene::register_texture`.
  - Updated `Loader::material` so each base `Engine.Material`'s valid cooked texture list (`Engine.Texture2D` /
    `Engine.TextureCube`, resolved once per base material via `in_levels` then `PackageStore::resolve` and cached in
    `Loader::resolved`) is registered directly in `Scene::textures`. `Scene::decode_texture` can now find and decode
    textures referenced only by cooked resource lists without returning `TextureError::NotInScene`.
  - Kept `Scene::placements` honest: visual helper hiding is not applied in `ow-assets::scene`, so collision remains
    completely independent.
- **Material chain reading, fallbacks, and PBR/emissive/tint channels (`crates/ow-host/src/material.rs`):**
  - Extended `MaterialInfo` with `vectors`, `normal_candidates`, `emissive_candidates`, `diffuse_tint` (default
    `[1.0, 1.0, 1.0]`), `emissive_color` (default `[0.0, 0.0, 0.0]`), `pub fn empty()`, and `pub fn vector(...)`.
  - Extended `DiffuseSource` with `RegularFallback`, `InspectedFallback`, `CookedPrimaryDif`, and `VectorColor`, plus
    `DiffuseSource::constant_color()`.
  - Updated `Reader::chain` and `Reader::base_material` to walk `VectorParameterValues` alongside
    `ScalarParameterValues` (strictly validating finite floats on `LinearColor` / `Color` structs and `OpacityMaskClipValue`),
    resolve cooked references with per-library caching and `in_levels` lookup, and expose `MaterialLibrary::register_textures_into`.
  - Ported `REGULAR_DIFFUSE_FALLBACKS` (`Mati_SancBuild4a` HLS master replacement), `INSPECTED_COLOR_FALLBACKS` (all
    13 opaque entries plus the 2 `glacier_primary_surface` entries), `INSPECTED_SCENE_RECIPES` (5 entries),
    `INSPECTED_DIFFUSE_TINTS`, `INSPECTED_UNLIT_CONSTANT_COLORS`, `INSPECTED_UNLIT_COLOR_MULTIPLIERS`, and
    `INSPECTED_EMISSIVE_MULTIPLIERS` (all labeled **UNVERIFIED** host visual approximations).
  - Improved `diffuse_source_for` so opaque/masked materials with multiple `_Dif`/`_Diff` (or multiple plain) cooked
    `Texture2D` entries pick a deterministic primary texture (filtering out overlay/smoke/detail/stub names and
    preferring a material-stem match) instead of falling back to `DiffuseSource::None`, while translucent/additive/modulate
    materials keep refusing ambiguous multi-`_Dif` guesses.
  - Added untextured `VectorParameterValues` colour fallback for opaque/masked materials (keeping untextured blended
    materials skipped so water/FX decals do not turn into opaque quads) and resolved `normal_candidates`,
    `emissive_candidates`, `diffuse_tint`, and `emissive_color` across named parameters, inspected fallbacks, and
    cooked `_Nrm`/`_Norm`/`_Emis`/`_Emi` suffixes.
- **Helper-mesh visual exclusion, expanded channels, and `MaterialSlot` (`crates/ow-host/src/draw.rs`):**
  - Ported `tools/prepare_level.py`'s `hidden_visual_mesh` (plus `is_collision_or_editor_material` catching
    `Mat_Collision` and `EditorOnly` helper placements): hides `Blocking_Cube`, unassigned/`Mat_Collision`
    `CollisionCube` (preserving `CollisionCube` placements with resolved non-collision materials such as Scooter's
    concrete street tiles), the 3 oversized `Sanctuary_P` `CollisionCube` helpers, the 3 oversized `BoxLrg` blocking
    volumes, unrecovered `Mat_CloudLayer_Light`/`Mat_CloudLayer_01` `Blocking_Plane` and `WorldTransition`
    `BasePlane_256x128` helper planes, and any placement surfaced exclusively with collision/editor-only materials.
  - Counted excluded visual helpers in `PlanStats::hidden_helpers` while keeping `Scene::placements` untouched.
  - Added narrow UE3/BL2 diffuse/normal/specular/emissive parameter aliases to `CHANNEL_NAMES` and `parameter_priority`
    (keeping masks/noise/cubemaps excluded), generalized `channel_candidates` / `normal_candidates` /
    `emissive_candidates`, and applied the two observed Sanctuary unassigned-section companion approximations
    (`SancBuild1_Trim` slot 1 and `ResistanceBanner_03` slot 1; **UNVERIFIED**).
  - Exposed `normal_candidates`, `emissive_candidates`, `diffuse_tint`, and `emissive_color` on `MaterialSlot` while
    preserving all existing fields so `crates/ow-host/src/render.rs` compiles unchanged with 0 warnings. For untextured
    opaque/masked slots with a `VectorColor` or non-white `diffuse_tint`, `MaterialSlot::new` populates `slot.constant`
    so `render.rs` immediately tints the 1x1 white texture by that linear colour; textured slots keep `slot.constant = None`.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `2942dd271`):
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,421 passed / 0 failed / 60 ignored` across 48 test binaries (`ow-assets`: `93 passed / 0 failed / 2 ignored`, +1 new test covering cooked-only texture registration, `Scene::decode_texture`, and `ParityMode::Reference` invariance; `ow-host`: `307 passed / 0 failed / 24 ignored`, +4 new tests covering `hidden_visual_mesh` helper exclusion, multi-`_Dif` cooked primary selection, inspected fallbacks, normal/emissive/tint extraction, `RegularFallback`, `MaterialSlot` fields, blended-skip guard, and `ParityMode::Reference` invariance).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
- Visual and installed-game validation: not run on this feature lane (heavy installed runs and Sanctuary screenshots
  are owned by Runner R).
- Real-game parity: not run (no real-game `bl-sdk` session granted). Every visual helper exclusion rule, material
  fallback table, multi-`_Dif` heuristic, channel alias, and tint/emissive approximation remains **UNVERIFIED** in the
  running game.

### Sensitive files touched

None (`src/`, `CMakeLists.txt`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `crates/ow-container/`, and
`crates/ow-package/` were not modified).
