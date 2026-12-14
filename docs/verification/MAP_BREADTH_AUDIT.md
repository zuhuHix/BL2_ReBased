# Borderlands 2 Installed Map Breadth Audit (`PHASE-5-80-MAP-AUDIT`)

AI-assisted (Antigravity / Gemini 4 Neon).

**Status: Host-side automated load and spawn-settlement audit only — NOT live running-game parity (`UNVERIFIED` against `Borderlands2.exe`).**

This record documents an automated breadth sweep across every persistent map (`*_P.upk`) and base entry/menu map (`Menumap.upk`, `FakeEntry.upk`, `ExampleEntry.upk`) discovered in a local Borderlands 2 installation (base game + all 9 installed map-bearing DLC packs). Per `AGENTS.md` rules 1 and 7, this file records only map package names, aggregate/per-map counts, elapsed times, and categorized failures or unsupported gaps — no game-derived asset payloads, coordinates, or extracted manifests.

## 1. Run Environment & Provenance

- **Date:** 2026-12-14
- **Branch / Base Commit:** `lane/phase-5-80-map-breadth-audit` from `origin/main` (`1aca77e40`)
- **Host Machine:** Windows (`PC-HUMMER`), Intel Core i7-14700K, 63.7 GB RAM
- **Toolchain:** `rustc 1.96.0 (ac68faa20 2026-05-25)`
- **Test Harness:** `crates/ow-host/src/fast_travel_station.rs` (`fast_travel_station::tests::audit_all_installed_bl2_maps_breadth`, `#[ignore]`)
- **Command (run under `tools/ue_lock.ps1` machine-wide lock):**
  ```powershell
  cargo test --release -p ow-host --lib fast_travel_station::tests::audit_all_installed_bl2_maps_breadth -- --ignored --nocapture
  ```
- **Raw Output Archive:** saved locally under ignored `local/map_breadth_audit.txt` (not tracked).
- **Total Wall-Clock Time:** `426,380 ms` (`7m 06.4s`; per-map `min = 514 ms`, `median = 5,015 ms`, `max = 7,722 ms`; store index warmup `695 ms` base + `1,636 ms` DLC root).

## 2. Methodology

1. **Deterministic Discovery & Non-Map Accounting:**
   - Scanned `<BL2_ROOT>/WillowGame/CookedPCConsole` (`914` `.upk`/`.umap` files): selected all `*_P.upk` (`37` playable persistent maps) plus special base menu/entry packages `Menumap.upk`, `FakeEntry.upk`, and `ExampleEntry.upk` (`3` packages); counted the remaining `874` non-map packages as skipped.
   - Scanned `<BL2_ROOT>/DLC/<PackName>/**` (`1,096` `.upk`/`.umap` files across installed DLC folders): selected all `*_P.upk` (`45` DLC persistent maps across 9 DLC packs: `Allium` 2, `Anemone` 8, `Aster` 10, `Flax` 1, `Iris` 8, `Lobelia` 1, `Nasturtium` 2, `Orchid` 8, `Sage` 5); counted the remaining `1,051` non-map DLC packages as skipped.
   - Sorted Base maps deterministically by folded stem, followed by DLC maps sorted by `(category, folded stem)`.
2. **Bounded-Memory `PackageStore` Reuse:**
   - Opened one warm `PackageStore` template over `WillowGame/CookedPCConsole` (`914` indexed packages) for base maps and one warm `PackageStore` template over `<BL2_ROOT>` (`2,010` indexed packages across base + DLC) for DLC maps.
   - Warmed each template's global index once via `global_candidates("Engine.Object")` (asserting `loaded_count() == 0` so zero `Arc<Package>` buffers remain retained in either template).
   - For each map, cloned only the lightweight index via `PackageStore::preview_clone()`, wrapped the entire load/collision/material/light/station/spawn pass in `std::panic::catch_unwind(AssertUnwindSafe(...))`, and dropped `DefStore`, `ObjectSpace`, `Scene`, `LevelCollision`, `MaterialLibrary`, `SceneLights`, and `FastTravelStationsState` immediately after recording counts.
   - **Architectural Note on DLC Sublevels:** Stock `ow-host` CLI currently roots `PackageStore` at `WillowGame/CookedPCConsole`. Auditing DLC maps required rooting the DLC `PackageStore` at `<BL2_ROOT>` so streaming DLC sublevels resolve alongside base engine packages, while `SceneAssets::new(CookedPCConsole)` lets `TfcStore` auto-discover sibling DLC `.tfc` directories. Live `--play` support for DLC maps will require the same multi-root or `<BL2_ROOT>` package store wiring.
3. **Per-Map Checks:**
   - `ow_assets::scene::Scene::load_at` (with `ParityMode::Off`, `IdentityPolicy::FirstInScanOrder`): load outcome (`Ok` / `Err` / `Panic`), elapsed ms, level count, placement count, decoded vs total static meshes, `PlayerStart` count, and `SceneSummary::gaps`.
   - `ow_assets::movement::level::build_with_options` with `CollisionOptions::full_play(sanctuary::landed_excluded_levels(&map))`: total collision brushes (`body_hulls`, `per_poly`, `bsp`, `terrain`).
   - `crate::material::MaterialLibrary::read`: material count, material read error count, referenced textures count, and textures missing an exporting package holder (`TexM`). (Does not CPU/GPU-decompress texture mip payloads.)
   - `crate::lighting::SceneLights::read`: dominant directional sun (`0`/`1`), sky light (`0`/`1`), and dynamic point/spot light count.
   - `FastTravelStationsState::load_from_scene`: interactive Fast Travel station count (`I`), New-U checkpoint count (`C`), total exit points, and station load errors.
   - Walkable spawn settlement within 180 fixed ticks (`1/60 s` each, idle input) under `Physics::Walking`:
     - `PlayerStart`: `sanctuary::spawn` settled onto `Physics::Walking` within 180 ticks.
     - `FastTravelExit`: `PlayerStart` absent or did not settle, but `FastTravelStationsState::initial_spawn_exit_point()` settled onto `Physics::Walking` within 180 ticks.
     - `Falling`: at least one `PlayerStart` or Fast Travel exit existed, but neither settled onto `Physics::Walking` within 180 ticks.
     - `NoSpawn`: neither a `PlayerStart` nor a Fast Travel exit point existed in the loaded levels.
   - `is_known_map_zone(&map)` and `map_zone_profile_for(&map)` coverage check.

## 3. Summary Totals

| Metric | Base Playable (`*_P`) | Base Menu / Entry | DLC (`*_P`, 9 packs) | Combined Total |
|---|---:|---:|---:|---:|
| Total `.upk`/`.umap` scanned | 914 (base tree) | *(included in base)* | 1,096 | 2,010 |
| Skipped non-map packages | 874 (base tree) | *(included in base)* | 1,051 | 1,925 |
| Persistent / entry maps discovered | 37 | 3 | 45 | **85** |
| `Scene::load_at` `Ok` | 37 | 3 | 45 | **85** |
| `Scene::load_at` `Err` | 0 | 0 | 0 | **0** |
| `Scene::load_at` `Panic` | 0 | 0 | 0 | **0** |
| Walkable spawn (`PlayerStart` + `FastTravelExit`) | **35 / 37** | **1 / 3** | **38 / 45** | **74 / 85** |
| — Settled via `PlayerStart` | 26 | 1 (`Menumap`) | 31 | 58 |
| — Settled via `FastTravelExit` fallback | 9 | 0 | 7 | 16 |
| — `Falling` (did not settle within 180 ticks) | 2 | 2 (empty stubs) | 6 | 10 |
| — `NoSpawn` (0 `PlayerStart`, 0 FT exits) | 0 | 0 | 1 | 1 |

### Aggregate Asset & Subsystem Totals (Across All 85 Loaded Maps)

- **Loaded levels (persistent + streamed):** `700`
- **Static mesh placements:** `299,067` total (`11,571` hidden)
- **Distinct static meshes referenced:** `19,385` (`19,385` decoded, `0` `not_yet`, `0` `refused`; `2` maps have `0` meshes: `ExampleEntry`, `FakeEntry`)
- **Collision brushes built:** `7,627,591` total (`24,894` `body_hulls`, `5,157,711` `per_poly`, `4,207` `bsp`, `2,113,426` `terrain`)
- **Materials & textures:** `17,200` materials read (`5` per-material read errors), `21,679` referenced textures (`0` missing holders)
- **Lights:** `59 / 85` maps with dominant directional sun, `81 / 85` maps with sky light, `30,041` dynamic point/spot lights
- **Fast Travel & New-U stations:** `64 / 85` maps with interactive Fast Travel stations, `73` interactive stations, `297` New-U checkpoints, `1,480` total exit points, `0` `FastTravelStationsState` errors
- **Zone profile catalog (`is_known_map_zone`):** `20 / 85` explicitly cataloged (`65 / 85` currently use fallback zone/biome defaults; biome distribution across profiles: `Arid Badlands: 67`, `Glacial Snow: 5`, `Cave Facility: 4`, `Industrial: 3`, `Front End: 2`, `Sanctuary Hub: 2`, `Tundra: 2`)

## 4. Full Per-Map Counts Table (85 Maps)

Legend:
- `Lvl`: loaded level packages (persistent + streamed sublevels)
- `Places`: total `StaticMeshComponent` placements
- `MeshDec`: decoded / total distinct static meshes
- `PS`: `PlayerStart` actors
- `Brush`: total `CollisionWorld` brushes
- `WalkableSpawn`: `PlayerStart` | `FastTravelExit` | `Falling` | `NoSpawn`
- `Mats`: `MaterialLibrary::read` material count
- `TexM`: referenced textures missing an exporting package holder
- `Lights`: `sun/sky/dynamic` (`sun` and `sky` are `0` or `1`)
- `FT(I/C)`: `interactive/checkpoints`
- `Known`: `is_known_map_zone` (`yes` / `no`)

### 4.1 Base Game (`WillowGame/CookedPCConsole` — 37 `*_P.upk` + 3 Menu/Entry = 40 Maps)

| Category | Map | Load | ms | Lvl | Places | MeshDec | PS | Brush | WalkableSpawn | Mats | TexM | Lights | FT(I/C) | Known |
|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|---:|---|---|---|
| Base | `Ash_P` | Ok | 3531 | 7 | 5082 | 309/309 | 2 | 130804 | PlayerStart | 232 | 0 | 1/1/176 | 1/7 | no |
| Base | `BanditSlaughter_P` | Ok | 2721 | 8 | 1140 | 74/74 | 1 | 123182 | PlayerStart | 77 | 0 | 0/1/161 | 0/1 | no |
| Base | `Boss_Cliffs_P` | Ok | 2767 | 11 | 2874 | 179/179 | 1 | 23063 | PlayerStart | 178 | 0 | 0/1/639 | 1/1 | no |
| Base | `Boss_Volcano_P` | Ok | 3009 | 10 | 1703 | 175/175 | 1 | 18123 | PlayerStart | 161 | 0 | 1/1/447 | 1/1 | no |
| Base | `Caverns_P` | Ok | 3352 | 9 | 4437 | 124/124 | 1 | 450051 | PlayerStart | 124 | 0 | 0/1/1015 | 1/3 | yes |
| Base | `Cove_P` | Ok | 2960 | 8 | 2223 | 248/248 | 1 | 40635 | FastTravelExit | 233 | 0 | 1/1/213 | 0/5 | yes |
| Base | `CraterLake_P` | Ok | 3364 | 7 | 6301 | 286/286 | 1 | 118432 | PlayerStart | 253 | 0 | 1/1/270 | 1/7 | no |
| Base | `CreatureSlaughter_P` | Ok | 2831 | 8 | 1157 | 162/162 | 1 | 32108 | PlayerStart | 129 | 0 | 1/1/73 | 0/1 | no |
| Base | `Dam_P` | Ok | 3610 | 6 | 6089 | 320/320 | 1 | 49160 | PlayerStart | 274 | 0 | 1/1/381 | 1/5 | yes |
| Base | `DamTop_P` | Ok | 3357 | 8 | 3347 | 277/277 | 1 | 52147 | PlayerStart | 276 | 0 | 1/1/38 | 1/2 | yes |
| Base | `ExampleEntry` | Ok | 514 | 1 | 0 | 0/0 | 1 | 0 | Falling | 0 | 0 | 0/0/0 | 0/0 | no |
| Base | `FakeEntry` | Ok | 567 | 1 | 0 | 0/0 | 4 | 0 | Falling | 0 | 0 | 0/0/0 | 0/0 | yes |
| Base | `FinalBossAscent_P` | Ok | 4276 | 8 | 3517 | 230/230 | 1 | 47058 | PlayerStart | 181 | 0 | 1/1/3912 | 1/3 | no |
| Base | `Fridge_P` | Ok | 3345 | 9 | 4762 | 98/98 | 1 | 447979 | PlayerStart | 123 | 0 | 0/1/787 | 1/4 | yes |
| Base | `Frost_P` | Ok | 4519 | 6 | 4424 | 345/345 | 0 | 116713 | FastTravelExit | 333 | 0 | 1/1/302 | 1/6 | yes |
| Base | `Fyrestone_P` | Ok | 4376 | 7 | 4215 | 308/308 | 1 | 150686 | Falling | 245 | 0 | 1/1/193 | 1/5 | yes |
| Base | `Glacial_P` | Ok | 4660 | 8 | 2128 | 246/246 | 1 | 126105 | PlayerStart | 240 | 0 | 1/1/140 | 2/1 | yes |
| Base | `Grass_Cliffs_P` | Ok | 4778 | 7 | 5318 | 364/364 | 1 | 156577 | FastTravelExit | 312 | 0 | 0/1/152 | 1/9 | no |
| Base | `Grass_Lynchwood_P` | Ok | 4240 | 7 | 5775 | 296/296 | 1 | 94320 | FastTravelExit | 292 | 0 | 1/1/286 | 1/6 | no |
| Base | `Grass_P` | Ok | 5015 | 7 | 4519 | 291/291 | 0 | 85776 | FastTravelExit | 257 | 0 | 1/1/254 | 3/6 | yes |
| Base | `HyperionCity_P` | Ok | 4775 | 8 | 7702 | 293/293 | 1 | 66580 | PlayerStart | 239 | 0 | 1/1/2199 | 1/4 | yes |
| Base | `HypInterlude_P` | Ok | 3897 | 5 | 2632 | 167/167 | 1 | 67938 | PlayerStart | 136 | 0 | 1/1/374 | 0/1 | no |
| Base | `Ice_P` | Ok | 4054 | 6 | 4395 | 276/276 | 1 | 116769 | PlayerStart | 281 | 0 | 1/1/407 | 1/7 | yes |
| Base | `IceCanyon_P` | Ok | 4356 | 7 | 5171 | 299/299 | 1 | 155772 | FastTravelExit | 285 | 0 | 1/1/209 | 1/6 | yes |
| Base | `Interlude_P` | Ok | 4661 | 8 | 4927 | 370/370 | 1 | 141159 | PlayerStart | 286 | 0 | 1/1/213 | 1/7 | yes |
| Base | `Luckys_P` | Ok | 3972 | 6 | 2460 | 200/200 | 1 | 72801 | PlayerStart | 191 | 0 | 1/1/112 | 0/2 | no |
| Base | `Menumap` | Ok | 2607 | 1 | 463 | 65/65 | 1 | 37595 | PlayerStart | 81 | 0 | 1/1/12 | 0/0 | yes |
| Base | `Outwash_P` | Ok | 4277 | 7 | 2471 | 221/221 | 1 | 42704 | PlayerStart | 181 | 0 | 1/1/96 | 1/2 | no |
| Base | `PandoraPark_P` | Ok | 5207 | 7 | 5689 | 302/302 | 1 | 88860 | FastTravelExit | 243 | 0 | 1/1/273 | 1/6 | no |
| Base | `RobotSlaughter_P` | Ok | 4472 | 7 | 1264 | 158/158 | 1 | 29445 | PlayerStart | 145 | 0 | 1/1/199 | 0/1 | no |
| Base | `Sanctuary_Hole_P` | Ok | 5027 | 8 | 2766 | 304/304 | 1 | 41647 | PlayerStart | 240 | 0 | 1/1/123 | 0/2 | yes |
| Base | `Sanctuary_P` | Ok | 5851 | 10 | 4446 | 430/430 | 1 | 156257 | PlayerStart | 381 | 0 | 1/1/1019 | 1/2 | yes |
| Base | `SanctuaryAir_P` | Ok | 5413 | 8 | 3656 | 382/382 | 1 | 136081 | PlayerStart | 322 | 0 | 1/1/1043 | 1/0 | yes |
| Base | `SouthernShelf_P` | Ok | 5616 | 11 | 4672 | 407/407 | 1 | 95610 | FastTravelExit | 379 | 0 | 1/1/345 | 1/8 | yes |
| Base | `SouthpawFactory_P` | Ok | 3583 | 5 | 3992 | 177/177 | 1 | 61680 | FastTravelExit | 147 | 0 | 0/1/347 | 1/2 | no |
| Base | `Stockade_P` | Ok | 4316 | 7 | 3109 | 320/320 | 0 | 106469 | Falling | 248 | 0 | 0/1/127 | 1/2 | no |
| Base | `ThresherRaid_P` | Ok | 3480 | 7 | 1014 | 123/123 | 1 | 91158 | PlayerStart | 108 | 0 | 0/1/22 | 0/1 | no |
| Base | `TundraExpress_P` | Ok | 5675 | 7 | 4806 | 362/362 | 1 | 86133 | PlayerStart | 334 | 0 | 1/1/117 | 2/7 | yes |
| Base | `TundraTrain_P` | Ok | 4076 | 7 | 1019 | 120/120 | 1 | 35082 | PlayerStart | 133 | 0 | 1/1/25 | 1/1 | no |
| Base | `VOGChamber_P` | Ok | 4187 | 9 | 1310 | 177/177 | 3 | 39363 | PlayerStart | 175 | 0 | 0/1/286 | 0/2 | no |

### 4.2 Installed DLC Maps (`DLC/<PackName>/Lic/Content/*_P.upk` — 45 Maps Across 9 Packs)

| Category | Map | Load | ms | Lvl | Places | MeshDec | PS | Brush | WalkableSpawn | Mats | TexM | Lights | FT(I/C) | Known |
|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|---:|---|---|---|
| DLC/Allium | `Hunger_P` | Ok | 4464 | 9 | 4036 | 234/234 | 1 | 42704 | Falling | 240 | 0 | 0/1/431 | 1/4 | no |
| DLC/Allium | `Xmas_P` | Ok | 4573 | 9 | 3492 | 199/199 | 1 | 69707 | Falling | 233 | 0 | 1/1/158 | 1/5 | no |
| DLC/Anemone | `BackBurner_P` | Ok | 5480 | 28 | 2184 | 366/366 | 1 | 106546 | PlayerStart | 318 | 0 | 1/1/80 | 2/1 | no |
| DLC/Anemone | `GaiusSanctuary_P` | Ok | 5520 | 18 | 4579 | 401/401 | 1 | 119039 | PlayerStart | 328 | 0 | 1/1/793 | 0/5 | no |
| DLC/Anemone | `Helios_P` | Ok | 7139 | 24 | 7174 | 548/548 | 0 | 99491 | FastTravelExit | 423 | 0 | 1/1/688 | 2/6 | no |
| DLC/Anemone | `OldDust_P` | Ok | 7012 | 19 | 5758 | 476/476 | 1 | 259025 | PlayerStart | 401 | 0 | 1/1/206 | 1/5 | no |
| DLC/Anemone | `ResearchCenter_P` | Ok | 6944 | 17 | 5578 | 390/390 | 1 | 198457 | PlayerStart | 320 | 0 | 0/1/661 | 2/4 | no |
| DLC/Anemone | `SanctIntro_P` | Ok | 6027 | 16 | 1951 | 276/276 | 1 | 85653 | PlayerStart | 257 | 0 | 1/1/520 | 1/0 | no |
| DLC/Anemone | `Sandworm_P` | Ok | 6613 | 17 | 3082 | 237/237 | 0 | 101606 | FastTravelExit | 210 | 0 | 1/1/192 | 1/2 | no |
| DLC/Anemone | `SandwormLair_P` | Ok | 4316 | 8 | 483 | 62/62 | 1 | 12041 | Falling | 61 | 0 | 1/0/38 | 0/1 | no |
| DLC/Aster | `CastleExterior_P` | Ok | 6212 | 9 | 4745 | 160/160 | 1 | 45547 | PlayerStart | 122 | 0 | 0/1/294 | 1/4 | no |
| DLC/Aster | `CastleKeep_P` | Ok | 4477 | 8 | 2356 | 99/99 | 4 | 9046 | PlayerStart | 74 | 0 | 0/1/109 | 1/2 | no |
| DLC/Aster | `Dark_Forest_P` | Ok | 5608 | 9 | 2234 | 127/127 | 1 | 54260 | Falling | 119 | 0 | 1/1/141 | 1/2 | no |
| DLC/Aster | `Dead_Forest_P` | Ok | 5225 | 8 | 4018 | 125/125 | 1 | 46983 | PlayerStart | 122 | 0 | 1/1/121 | 1/6 | no |
| DLC/Aster | `Docks_P` | Ok | 5019 | 8 | 2318 | 153/153 | 1 | 130394 | PlayerStart | 133 | 0 | 0/1/109 | 1/4 | no |
| DLC/Aster | `Dungeon_P` | Ok | 4270 | 9 | 5137 | 63/63 | 1 | 27203 | PlayerStart | 66 | 0 | 0/1/783 | 1/6 | no |
| DLC/Aster | `DungeonRaid_P` | Ok | 4346 | 7 | 1932 | 118/118 | 1 | 12516 | PlayerStart | 92 | 0 | 0/1/86 | 0/1 | no |
| DLC/Aster | `Mines_P` | Ok | 6008 | 9 | 4163 | 129/129 | 1 | 100270 | Falling | 140 | 0 | 0/1/664 | 1/4 | no |
| DLC/Aster | `TempleSlaughter_P` | Ok | 4769 | 5 | 2462 | 100/100 | 1 | 18921 | PlayerStart | 87 | 0 | 0/1/185 | 0/1 | no |
| DLC/Aster | `Village_P` | Ok | 5854 | 8 | 3295 | 190/190 | 1 | 129198 | PlayerStart | 181 | 0 | 0/1/188 | 1/1 | no |
| DLC/Flax | `Pumpkin_Patch_P` | Ok | 7325 | 6 | 5556 | 254/254 | 1 | 89769 | PlayerStart | 207 | 0 | 1/1/300 | 1/2 | no |
| DLC/Iris | `Iris_DL1_P` | Ok | 5884 | 8 | 4227 | 248/248 | 1 | 134800 | PlayerStart | 221 | 0 | 1/1/511 | 0/3 | no |
| DLC/Iris | `Iris_DL1_TAS_P` | Ok | 5544 | 7 | 2892 | 175/175 | 1 | 55277 | PlayerStart | 161 | 0 | 1/1/686 | 0/2 | no |
| DLC/Iris | `Iris_DL2_Interior_P` | Ok | 5622 | 6 | 3683 | 226/226 | 1 | 98802 | PlayerStart | 190 | 0 | 0/1/200 | 0/1 | no |
| DLC/Iris | `Iris_DL2_P` | Ok | 6043 | 7 | 3920 | 279/279 | 1 | 59601 | PlayerStart | 248 | 0 | 1/1/302 | 1/2 | no |
| DLC/Iris | `Iris_DL3_P` | Ok | 6870 | 7 | 4669 | 280/280 | 1 | 40516 | PlayerStart | 247 | 0 | 1/1/395 | 1/3 | no |
| DLC/Iris | `Iris_Hub2_P` | Ok | 6308 | 9 | 3300 | 320/320 | 1 | 53348 | PlayerStart | 263 | 0 | 1/1/127 | 1/4 | no |
| DLC/Iris | `Iris_Hub_P` | Ok | 6756 | 9 | 4508 | 379/379 | 1 | 63840 | PlayerStart | 331 | 0 | 1/1/249 | 1/7 | no |
| DLC/Iris | `Iris_Moxxi_P` | Ok | 4289 | 2 | 545 | 85/85 | 1 | 23864 | FastTravelExit | 70 | 0 | 0/1/147 | 1/0 | no |
| DLC/Lobelia | `TestingZone_P` | Ok | 6833 | 5 | 3919 | 129/129 | 1 | 38677 | PlayerStart | 153 | 0 | 1/1/277 | 1/0 | no |
| DLC/Nasturtium | `Distillery_P` | Ok | 5754 | 13 | 4789 | 201/201 | 1 | 96982 | PlayerStart | 220 | 0 | 1/1/276 | 1/4 | no |
| DLC/Nasturtium | `Easter_P` | Ok | 6373 | 12 | 4884 | 166/166 | 1 | 105415 | PlayerStart | 209 | 0 | 0/1/86 | 1/4 | no |
| DLC/Orchid | `Orchid_Caves_P` | Ok | 6152 | 9 | 2961 | 152/152 | 1 | 230290 | PlayerStart | 155 | 0 | 1/1/208 | 1/4 | no |
| DLC/Orchid | `Orchid_Caves_Raid_P` | Ok | 4343 | 1 | 115 | 12/12 | 0 | 8542 | NoSpawn | 14 | 0 | 0/0/0 | 0/0 | no |
| DLC/Orchid | `Orchid_OasisTown_P` | Ok | 7722 | 6 | 4762 | 356/356 | 1 | 104046 | PlayerStart | 308 | 0 | 1/1/172 | 1/9 | no |
| DLC/Orchid | `Orchid_Refinery_P` | Ok | 6246 | 6 | 5640 | 227/227 | 1 | 91278 | Falling | 172 | 0 | 1/1/1273 | 1/3 | no |
| DLC/Orchid | `Orchid_SaltFlats_P` | Ok | 7431 | 10 | 4799 | 285/285 | 1 | 84743 | PlayerStart | 244 | 0 | 1/1/95 | 1/11 | no |
| DLC/Orchid | `Orchid_ShipGraveyard_P` | Ok | 6953 | 6 | 4956 | 328/328 | 1 | 74466 | FastTravelExit | 262 | 0 | 1/1/220 | 1/3 | no |
| DLC/Orchid | `Orchid_Spire_P` | Ok | 6871 | 7 | 2999 | 234/234 | 1 | 32632 | FastTravelExit | 201 | 0 | 1/1/55 | 2/2 | no |
| DLC/Orchid | `Orchid_WormBelly_P` | Ok | 5406 | 5 | 672 | 65/65 | 1 | 58791 | FastTravelExit | 58 | 0 | 0/1/145 | 0/1 | no |
| DLC/Sage | `Sage_Cliffs_P` | Ok | 5907 | 7 | 3228 | 147/147 | 0 | 157632 | FastTravelExit | 144 | 0 | 1/1/106 | 1/7 | no |
| DLC/Sage | `Sage_HyperionShip_P` | Ok | 5564 | 4 | 1434 | 145/145 | 1 | 23305 | PlayerStart | 129 | 0 | 1/1/141 | 1/1 | no |
| DLC/Sage | `Sage_PowerStation_P` | Ok | 6827 | 7 | 4522 | 280/280 | 1 | 58093 | PlayerStart | 213 | 0 | 1/1/170 | 1/4 | no |
| DLC/Sage | `Sage_RockForest_P` | Ok | 6850 | 7 | 4214 | 219/219 | 2 | 66154 | PlayerStart | 176 | 0 | 1/1/224 | 1/9 | no |
| DLC/Sage | `Sage_Underground_P` | Ok | 6960 | 5 | 3921 | 255/255 | 1 | 176099 | PlayerStart | 222 | 0 | 1/1/242 | 2/11 | no |

## 5. Failure, Partial/Fallback, and Unsupported Category Breakdown

1. **`Scene::load_at` Failures & Panics:**
   - `0` errors and `0` panics across all `85` discovered maps.
2. **Spawn Settlement Fallbacks (`FastTravelExit`, 16 maps):**
   - **Base playable (9):** `Cove_P`, `Frost_P`, `Grass_Cliffs_P`, `Grass_Lynchwood_P`, `Grass_P`, `IceCanyon_P`, `PandoraPark_P`, `SouthernShelf_P`, `SouthpawFactory_P`.
   - **DLC (7):** `Helios_P`, `Sandworm_P`, `Iris_Moxxi_P`, `Orchid_ShipGraveyard_P`, `Orchid_Spire_P`, `Orchid_WormBelly_P`, `Sage_Cliffs_P`.
   - In these maps either `PlayerStart` count is `0` (`Frost_P`, `Grass_P`, `Helios_P`, `Sandworm_P`, `Sage_Cliffs_P`) or the raw `PlayerStart` did not settle onto `Physics::Walking` within 180 ticks, whereas `FastTravelStationsState::initial_spawn_exit_point()` settled onto a walkable collision surface.
3. **Non-Settling Spawns (`Falling`, 10 maps):**
   - **Empty entry stubs (2, expected — 0 meshes and 0 collision brushes):** `ExampleEntry` (`PS=1`), `FakeEntry` (`PS=4`).
   - **Base playable (2):** `Fyrestone_P` (`PS=1`, `FT_I=1`, `150,686` brushes), `Stockade_P` (`PS=0`, `FT_I=1`, `106,469` brushes).
   - **DLC (6):** `Hunger_P` (`DLC/Allium`), `Xmas_P` (`DLC/Allium`), `SandwormLair_P` (`DLC/Anemone`), `Dark_Forest_P` (`DLC/Aster`), `Mines_P` (`DLC/Aster`), `Orchid_Refinery_P` (`DLC/Orchid`).
   - These 8 playable maps have substantial geometry and collision brushes (`12,041`–`150,686`), yet neither the first `PlayerStart` nor `initial_spawn_exit_point()` settled onto `Physics::Walking` within 180 ticks (for example, due to an elevated spawn drop exceeding 180 ticks, a station exit embedded in or offset from a non-blocking/dynamic/Kismet floor, or a `ResurrectTravelStation` / level-transition spawn point not yet preferred by `sanctuary::spawn`). They remain open items for map-by-map spawn inspection.
4. **Maps Without Standalone Spawn Actors (`NoSpawn`, 1 map):**
   - `Orchid_Caves_Raid_P` (`DLC/Orchid`, `1` level, `115` placements, `12/12` meshes, `8,542` brushes, `0` `PlayerStart`, `0` `FastTravelStation`/`ResurrectTravelStation`, `0` lights). Likely relies on level-transition / Kismet teleporter entry rather than standalone `PlayerStart` or Fast Travel station actors.
5. **Material Read Errors:**
   - `5` materials reported a non-fatal `MaterialInfo::error` across `17,200` materials read (`0.03%`); `0` referenced textures were missing an exporting package holder (`TexM = 0` across all `21,679` referenced textures). Note that this audit checks package holder resolution only and does **not** decode `.tfc`/mip pixel data or upload textures to a GPU.
6. **Unsupported Categories Reported in `SceneSummary::gaps` (3 categories):**
   - `Bsp | BSP model geometry`: `699` occurrences across `85` maps (`Scene` records BSP geometry as a scene-level gap; `level::build_with_options` independently builds `4,207` BSP collision brushes).
   - `Terrain | terrain height and layer data`: `429` occurrences across `85` maps (`Scene` records terrain as a scene-level gap; `level::build_with_options` independently builds `2,113,426` terrain collision brushes).
   - `Texture | a texture class ow-assets does not read (it reads Texture2D and TerrainWeightMapTexture)`: `75` occurrences across `85` maps (e.g., `TextureCube` / render-target texture classes).
7. **Zone Profile Coverage (`is_known_map_zone`):**
   - Only `20 / 85` maps are explicitly registered in `KNOWN_MAP_ZONE_SPECS`; the remaining `65 / 85` maps (including all `45` DLC maps and `20` base maps) fall back to default zone/biome heuristics.

## 6. Honest Parity Caveat (`AGENTS.md` Rule 7)

- **This audit does NOT claim "all maps work."** It shows only that the Rust host's headless loaders (`Scene::load_at`, `level::build_with_options`, `MaterialLibrary::read`, `SceneLights::read`, `FastTravelStationsState::load_from_scene`) parsed `85 / 85` installed persistent/entry map packages without errors or panics, decoded `19,385 / 19,385` static meshes, and settled an idle pawn onto `Physics::Walking` within 180 ticks on `74 / 85` maps (`35 / 37` base playable `*_P`, `1 / 3` base menu/entry, `38 / 45` DLC `*_P`), with `10` maps falling and `1` map having no standalone spawn actor.
- **Not live running-game parity:** No map in this sweep was compared against a running `Borderlands2.exe` session (`bl-sdk` / RTSE). GPU texture decoding and rendering, shader parity, BSP/terrain visual fidelity, Kismet/level-streaming triggers, doors/elevators, enemy spawns, mission scripting, audio banks, and full-map traversal beyond idle spawn settlement were **not** tested here and remain **`UNVERIFIED`**.
