## 2026-12-08: Sanctuary landed world exclusions and full play floor collision

AI-assisted (Antigravity / Gemini 4 Neon). Lane `lane/f1-sanctuary-world-floor-pillar`.

### Scope

Fixes two Sanctuary playability regressions in the Rust host (`ow-host --play` and `--map Sanctuary_P`) while keeping
`Scene::load_at`, `ow_assets::movement::level::build`, `ow-host --walk` (digest `fd6551c9598c8ec7`), `--slice-gate`,
and `ParityMode::Reference` completely unchanged:

1. **Giant takeoff/airborne mission geometry cutting through landed Sanctuary**: `Sanctuary_Outer` (29 placements;
   prior UE5 host decision `docs/decisions/2026-09/2026-09-25-01-landed-walk-excludes-sanctuary-outer.md`) was still
   rendered by `DrawPlan` and included in play collision.
2. **Falling through Sanctuary floors in `--play`**: `level::build` only converted static meshes with non-empty
   `RB_BodySetup` hulls, omitting blocking static meshes without a body (`681` placements, including sidewalks, roads,
   and Roland's Archives floors), blocking meshes with empty hulls (`50` placements), persistent-level BSP models
   (`2` active root models, `571` triangles), and `Engine.Terrain` actors (`8` meshes, `10,390` triangles, including
   `Terrain_3` under the central plaza and `Terrain_6` under Moxxi's street).

No third-party crate, dependency, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, or sensitive
core package/container file was changed.

### Problem 1 diagnosis: exact airborne/takeoff objects uncovered in `Sanctuary_P`

Inspection of all 10 streamed sublevels of `Sanctuary_P` (`4,446` placements total) identified **`Sanctuary_Outer`**
(`29` placements: `23` serialized-visible, `6` serialized-hidden) as the sole source of airborne/takeoff mission
geometry intersecting landed Sanctuary:

- **`TheWorld.PersistentLevel.InterpActor_29.StaticMeshComponent_393`** (`Prop_Skybox.Meshes.SanctuarySky`,
  `Engine.InterpActor`, visible): world AABB `(-1544, -9226, -7359) .. (19849, 8696, 9616)`, extent
  `21393 x 17922 x 16976 uu`, `7,416` triangles, materials `Mat_Sanctuary_Teleported`,
  `Mat_Sanctuary_Drill_Teleported`, `Mat_Sanctuary_Rock_Teleported`. This is the massive liftoff/teleported city hull,
  drill, and rock shell cutting directly through the middle of landed Sanctuary.
- **`TheWorld.PersistentLevel.InterpActor_23.StaticMeshComponent_5313`**
  (`FX_ENV_Sanctuary.Meshes.SanctuarySkybox_Antenna1`, `Engine.InterpActor`, visible): extent `1684 x 731 x 2378 uu`,
  world AABB `(8291, -2804, 4414) .. (9975, -2073, 6792)`, material `Mat_Sanctuary_Teleported`.
- **`TheWorld.PersistentLevel.InterpActor_25.StaticMeshComponent_5335`**
  (`FX_ENV_Sanctuary.Meshes.SanctuarySkybox_Antenna2`, `Engine.InterpActor`, visible): extent `438 x 21 x 2026 uu`,
  world AABB `(7902, -5485, 5230) .. (8341, -5465, 7256)`.
- **Six giant `Prop_Garbage.Meshes.BoxLrg` `Engine.InterpActor` slabs** (`InterpActor_20`, `_26`, `_28`, `_32`, `_33`,
  `_34`), up to `4385 x 2031 x 183 uu` and `3851 x 3221 x 457 uu` (including `_34` over player start,
  `2026-09-23-03`): `draw.rs` previously hid only `_26`, `_33`, and `_34`, leaving `_20`, `_28`, and `_32` rendered and
  all six in collision.
- **Ten skybox building/roof shells** (`InterpActor_4`, `_14`, `_15`, `_16`, `_18`, `_19`, `_21`, `_22`, `_27`, `_30`,
  using `Sanc_Building01_Skybox` and `Sanc_Building01_Roof_Skybox`) and **three `NewHavenBuilding_05`** actors
  (`InterpActor_5`, `_6`, `_7`).
- **Six serialized-hidden `Common_Meshes.CollisionCube` actors** (`InterpActor_1`, `_3`, `_8`, `_9`, `_10`, `_11`) and
  **one `WorldTransition` plane** (`StaticMeshCollectionActor_33.StaticMeshActor_SMC_249`).

Other checked sublevels and central-spire objects:

- `SkeletalMeshActor_2` (`Prop_SancBuildings_02.Meshes.Skel_SanctuaryCentralPillar` in `Sanctuary_Dynamic`) is an
  `Engine.SkeletalMeshComponent` and is not collected into `Scene::placements` or rendered by `DrawPlan`; no fake
  geometry was introduced.
- The `Sanctuary_Dynamic` central plinth pieces (`SanctuaryPlatformInner`/`Middle`/`Outer` at `z 3495..3703`, four
  `SancPillarArticulatedArm`s at `z 2981..3704`, `MetalCylinder` pit liner at `z 556..3607`, and
  `SancPillarArticulatedBase` below the plinth) form the landed central plaza platform and remain kept.
- `Sanctuary_Combat`, `Sanctuary_Light`, `Sanctuary_Land`, `Sanctuary_FX`, `Sanctuary_Side`, and `Sanctuary_Px`
  contain active landed town geometry (sidewalks, Zed's office, roads, fences, props) and remain included.

### What changed

- **`crates/ow-assets/src/scene.rs`**:
  - Added `Scene::decode_terrains_excluding` and `Scene::decode_bsp_batches_excluding` (ASCII case-insensitive level
    filtering), with `decode_terrains` and `decode_bsp_batches` delegating with `&[]`.
  - Added `DecodedTerrains::mesh_levels` to preserve owning level names per decoded terrain mesh.
- **`crates/ow-assets/src/movement/level.rs`**:
  - Kept `level::build` behavior bit-identical by delegating to `build_with_options(..., &CollisionOptions::walk_default())`.
  - Added `CollisionOptions` (`walk_default()`, `full_play(excluded_levels)`) and `build_with_options`:
    - Skips placements, BSP models, and terrains owned by any level in `excluded_levels`.
    - When `per_poly_fallback` is enabled and a blocking placement has `BodyState::NoBody` or empty `body.hulls`,
      checks component `BlockNonZeroExtent` and non-collection owner actor `bCollideActors`/`bBlockActors` where
      declared (excluding non-colliding skybox/FX `InterpActor`s such as `BorealisMesh`, `Moon`, `MoonBase02`, and
      hidden `SantuaryDome_Smesh`), then converts LOD 0 triangles via `Brush::from_triangle` while preserving the
      placement's ordinal `Brush::source` and populating `placement_sources`.
    - When `include_bsp` is enabled, decodes solid persistent-level root `Engine.Model` geometry (skipping
      `PF_NOT_SOLID | PF_FAKE_BACKDROP | PF_PORTAL`) into `Brush::from_triangle` brushes with non-overlapping
      `Brush::source` IDs starting at `scene.placements.len()`.
    - When `include_terrain` is enabled, decodes non-excluded `Engine.Terrain` meshes into `Brush::from_triangle`
      brushes with subsequent non-overlapping `Brush::source` IDs.
  - Added `LevelCollision::extra_source_labels` and `LevelCollision::source_labels(&self, scene)` plus per-category
    fields in `CollisionCensus` (`skipped_excluded_level`, `placed_per_poly`, `per_poly_brushes`, `bsp_models`,
    `bsp_brushes`, `terrain_meshes`, `terrain_brushes`).
- **`crates/ow-assets/src/movement/sanctuary.rs`**:
  - Added `SANCTUARY_LANDED_EXCLUDED_LEVELS` (`["Sanctuary_Outer"]`), `landed_excluded_levels(map)`,
    `load_for_play_at`, and `load_with_options_at`; kept `load`, `load_at`, and `run` unchanged on `walk_default()`.
- **`crates/ow-host/src/draw.rs`**:
  - Added `PlanStats::excluded_level` and `DrawPlan::build_lit_excluding`; kept `build`, `build_with`, and `build_lit`
    unchanged.
- **`crates/ow-host/src/main.rs`**:
  - Wired `scene_window` (`--map`) and `play` (`--play`) to apply `sanctuary::landed_excluded_levels` to terrain, BSP,
    and `DrawPlan::build_lit_excluding`.
  - Wired `play` to use `sanctuary::load_for_play_at` and `loaded.collision.source_labels(&loaded.scene)`.
- **Tests (`crates/ow-assets/src/movement/tests.rs`, `crates/ow-host/src/draw/tests.rs`)**:
  - Added synthetic unit tests (no install required) covering `landed_excluded_levels`, `build_with_options`
    `excluded_levels`, `per_poly_fallback` on both `NoBody` and empty `RB_BodySetup`, non-colliding owner filtering,
    BSP and terrain triangle brush landing, non-overlapping source IDs, and `DrawPlan::build_lit_excluding`.
  - Added `#[ignore]` real-install Sanctuary tests verifying `Sanctuary_Outer` exclusion in both collision and
    `DrawPlan`, full-play collision census and build/walk timing, and 12 floor-drop probes across town.

### Verification

- **Static & crate-edge checks (`python tests/crate_edges_test.py`)**: `21/21 OK`.
- **Unit tests (`cargo test -p ow-assets -p ow-host --locked -j 8`, JDK 21 in `PATH`)**:
  - `ow-assets`: `146 passed / 0 failed / 6 ignored` (0 warnings).
  - `ow-host`: `405 passed / 0 failed / 43 ignored` (0 warnings).
- **Real-install Sanctuary full-play collision & floor drops (`cargo test --release -p ow-assets --locked sanctuary_landed_full_play_collision_and_floor_drops -- --ignored --nocapture`)**: `1 passed / 0 failed`:
  - Excluded `29` `Sanctuary_Outer` placements (`0` brushes from `Sanctuary_Outer`).
  - Full-play collision census: `156,257` total brushes (`4,186` hull brushes, `141,110` per-poly brushes from `523`
    placements, `571` BSP brushes from `2` models, `10,390` terrain brushes from `8` meshes; `0` out-of-bounds, `1`
    degenerate triangle refused).
  - Timing: isolated `build_with_options` in `0.143 s`; `1050`-tick scripted walk in `0.003 s` (`passed=true`,
    `fell_through=false`, `stuck=false`, `lowest_z=2800.03`).
  - All `12/12` Maya floor-drop probes landed solidly (`Physics::Walking`):
    - Spawn `(655.6, -6348.9, 2860.0)` -> `z = 2800.03` (`CollisionCube`)
    - Main street / south plaza `(8424.0, -1500.0, 3850.0)` -> `z = 3692.03`
    - Central plinth ring west `(8000.0, 632.0, 3950.0)` -> `z = 3777.12` (`SanctuaryPlatformInner`)
    - Central plaza north `(8424.0, 1500.0, 3950.0)` -> `z = 3751.06` (`SanctuaryPlatformMiddle`)
    - Central plaza terrain east `(9600.0, 632.0, 3850.0)` -> `z = 3686.62` (`Terrain_3`)
    - Roland's HQ / Archives upper `(12480.0, 857.3, 4456.0)` -> `z = 4339.08`
    - Roland's HQ / Archives center `(12600.0, 650.0, 4456.0)` -> `z = 4336.03` (`RolandsArchivesFloors`)
    - Dr. Zed's clinic interior `(8600.0, -4500.0, 3850.0)` -> `z = 3680.03` (`ZedsOfficeInterior`)
    - Moxxi's interior `(4000.0, 5200.0, 3800.0)` -> `z = 3607.80` (`RedCarpet`)
    - Pierce Station / north plaza `(8900.0, 3100.0, 3900.0)` -> `z = 3820.71`
    - Moxxi's exterior / north street `(7500.0, 4800.0, 3850.0)` -> `z = 3544.88` (`Terrain_6`)
    - Scooter's stairs `(6200.0, -2800.0, 3600.0)` -> `z = 3214.56` (`Sanc_Stairs`)
- **Real-install landed Sanctuary `DrawPlan` test (`cargo test --release -p ow-host --locked sanctuary_landed_draw_plan_excludes_sanctuary_outer_takeoff_meshes -- --ignored --nocapture`)**: `1 passed / 0 failed` (`all drawn=4126`, `landed drawn=4107`, `excluded_level=29`; `SanctuarySky`, `SanctuarySkybox_Antenna1`, `SanctuarySkybox_Antenna2`, `Sanc_Building01_Skybox`, and `Sanc_Building01_Roof_Skybox` absent).
- **Headless `--walk` baseline (`ow-host --walk`)**: `PASS`, `ticks 1050`, exact digest `fd6551c9598c8ec7`.
- **Headless `--slice-gate`**: `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`.
- **Visual validation**: not run in an interactive windowed session on this lane (only programmatic `DrawPlan` and
  headless collision/drop verification ran).

### UNVERIFIED items

- Per-polygon static mesh fallback (`per_poly_fallback`), BSP `PolyFlags` solid filtering
  (`PF_NOT_SOLID | PF_FAKE_BACKDROP | PF_PORTAL`), terrain triangle collision, and `blocks_pawn_per_poly` owner/component
  flag filtering are host approximations (**UNVERIFIED** against Borderlands 2's native kDOP / PhysX / Kismet
  level-streaming collision rules).
- Blocking volumes (`tools/collision_volumes.py`) remain unported (`NotYet`).
- Visual parity of landed Sanctuary in windowed `--play` and the absent pre-takeoff central monolith
  (`SkeletalMeshActor_2`) remain **UNVERIFIED** in the running game.
