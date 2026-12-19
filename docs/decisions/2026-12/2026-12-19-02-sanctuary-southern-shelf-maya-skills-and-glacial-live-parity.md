## 2026-12-19: Sanctuary, Southern Shelf, Maya 3-Tree Skills, and Glacial Live-Ground-Truth Parity Wave

AI-assisted (Antigravity / Gemini 4 Neon).

## Decision

Land the 23-lane vertical-slice parity wave on `main`, unifying:

1. **`ow-assets` runtime extraction & complex collision (`scene.rs`, `movement/level.rs`, `story_cast.rs`, `localization.rs`)**:
   - Route `StaticMesh` assets with `UseSimpleBoxCollision == false` or `UseSimpleLineCollision == false` to bounded per-polygon LOD 0 triangle collision (`MAX_PER_POLY_TRIANGLES_PER_PLACEMENT = 65_536`, preserving finite/degenerate/world-bound checks).
   - Add additive runtime extractors for named level anchors (`WillowWaypoint`, `WillowPopulationPoint`, `InterpActor`, `DecalActor`), wall decals (`DecalComponent`), skeletal world props / cloth banners, and `StaticMeshComponent` lighting metadata (`IrrelevantLights`, `bAcceptsLights`, `bAcceptsDynamicLights`).
   - Expand `story_cast` with all 14 Sanctuary cast archetypes (`Moxxi`, `Roland`, `Lilith`, `DrZed`, `Tannis`, `CrazyEarl`, `TargetDummy`, `CitizenMale`, `CitizenFemale`, `ResistanceFighter`, plus existing cast) and `*_Titlecard` suffix / `Anim_SouthernShelf` hints.
   - Extend `localization` to decode `AIPawnBalanceDefinition` `PlayThroughs[0]` / `TransformedNames`, duo-boss pairing, and `AIClassDefinition.DefaultDisplayName` cleanly at runtime.
2. **`ow-host` rendering, audio, HUD, and gameplay parity across `Glacial_P`, `Sanctuary_P`, and `SouthernShelf_P`**:
   - Gate `render.rs`'s `sun_occluded` `0.12` `c1_lin` crush on twilight so Sanctuary's daylight indoor meshes preserve warm baked bounce while Glacial twilight stays calibrated.
   - Upgrade `terrain_draw.rs` and `bsp_draw.rs` to compiled D3D9 quadratic SkyLight, Phong specular, zero fake `RimShader_Color`, dynamic point/spot lights, BSP `sun_occluded`, and terrain `*_Nrm` normal maps.
   - Add bounded `PostProcessVolume` per-camera priority stacking, extended 200 s `Sanctuary_Light` and `SouthernShelf_Light` Day/Night decoding, `Scene_TonemapperScale` bloom exposure headroom capping, 3D vending machines, `Sanctuary_Px` cloth banners / slot machines / pylons, allowlisted `DMat_GrafittoBurrito` graffiti decals, and `Master_Switch` dome emissive resolution.
   - Apply the 6 `gemini-helium` live-ground-truth `Glacial_P` visual parity orders (indoor neutral slate-steel, cerulean twilight sky, `0.14` ink floor & distant fog-ink dissolve, no actor double-inking, `Mat_FrozenLake` crystalline sheen, Knuckle Dragger twilight fill & `light_mask.b` edge gating, and right-aligned `ObjectiveComplete` fanfare width).
   - Complete Maya's 30-skill 3-tree catalog, Phaselock stock bubble / lift / bob & 7 capstone VFX emitters, C1 smoothstep Siren cast arms, 4-element Sanctuary Firing Range trials, bidirectional vertical-slice Fast Travel & `WaterfrontToGlacial` arrival preference, Crazy Earl Black Market Eridium SDUs, Southern Shelf story-spawn dedup / music / 6 Ch.2 titlecard Wwise stings / 3 cooked Ch.2 titlecards, Normal-Mode elemental matrix & grenade archetypes, interact arbiter, kill-skill HUD buffs, floating damage callouts, and New-U round-robin respawn exits.

## Verified vs `UNVERIFIED`

- **Verified against installed packages / live `Borderlands2.exe` telemetry (`local/realgame/`):**
  - Live `Borderlands2.exe` 1280x720 FOV-90 reference captures + `live_env.json` across `Sanctuary_P`, `Glacial_P` (`02_pond`, `03_cabinet`, `04_switch`), and `SouthernShelf_P` confirmed directional sun, SkyLight, HeightFog, and `PostProcessVolume` priorities (saves backed up and verified byte-identical after capture).
  - Read-only installed-package decode checks confirmed all 14 Sanctuary skeletal archetypes, 3 Southern Shelf cooked titlecards, 6 Ch.2 TitleCard Wwise stings, 4 bounded Sanctuary `PostProcessVolume`s, 200 s `Sanctuary_Light` extended Day/Night curves, 48 Southern Shelf / 45 Sanctuary complex collision meshes, 293 Sanctuary decals, 26 `Sanctuary_Px` cloth banners, and 57 Southern Shelf population spawns.
  - Automated gates green: `ctest` (174/174), `tools/verify_packages.py` (9/9 packages, 3,339/3,339 class bodies), `tests/crate_edges_test.py` (21/21), `tools/leak_gate.py` (0 errors), `cargo build --release` (0 warnings), `cargo test --workspace` (100% pass), and 14/14 live 1280x720 Vulkan captures (`Glacial_P` 9.49/10, `Sanctuary_P` 7.8/10, `SouthernShelf_P` 6.4/10, plus `OW_RENDER_SCALE=0.75`, 0 `wgpu` errors).
- **`UNVERIFIED` (host heuristics / pending live in-game confirmation):**
  - All new procedural shader calibrations, bloom headroom curves, ink floors, decal projection math, Maya skill scaling / VFX / timing rules, elemental matrix / grenade / viewmodel curves, Crazy Earl SDU curves, Kismet stand-in graphs, and round-robin respawn heuristics remain labeled `UNVERIFIED` in code until confirmed directly in the running game.
