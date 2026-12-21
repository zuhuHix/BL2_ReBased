## 2026-12-21: Wave G3 — PopulationPoint Den Holes, Mesh-Particle Advertisement Signs, and Live Bink 2 Angel VoG

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

During Wave G2-2's `ORACLE-LIVE-3` audit of `Glacial_P`, two real cooked environmental elements visible in real-game
screenshots (`ref_01` and `ref_03`) were missing from `ow_assets::scene::Scene::placements`:

1. **Bullymong den holes in the Knuckle Dragger arena (`ref_03`):** `Glacial_Dynamic.upk` places the three arena
   den-hole crowns (`Prop_PrimalBeastDen.Mesh.PrimalBeastDenTop`) as child `StaticMeshComponent`s owned by
   `WillowGame.WillowPopulationPoint` (`WillowPopulationPoint_2`, `_66`, `_67`, plus `_10`, `_23`, `_31` elsewhere in
   the sublevel), alongside `WillowGame.Perch` (`PrimalBeastSpike` / `PrimalBeastSpikeBase`), `Engine.KActor`
   (`BrokenClaptrap_01`), and `WillowGame.WillowWaterSMActor` (`WaterPlaneVertex300`). None of those four owner classes
   were listed in `PLACED_OWNER_CLASSES`.
2. **Claptrap's Place `"WELCOME"` sign (`ref_01`):** `Glacial_Dynamic.upk` places the mid-distance sign at Claptrap's
   Place via `Engine.Emitter` (`Emitter_2` and `Emitter_25`) referencing `FX_ENV_Advertisements.Particles.Part_Welcome`,
   whose 15 `ParticleSpriteEmitter` LODs use local-space `ParticleModuleTypeDataMesh` modules (`Smesh_SignBackground` +
   `Mat_WelcomeSign2` and `SignLetter_Smesh` + `Mat_SignLetters`) rather than `StaticMeshActor`s.
3. **Beat 4 Angel VoG live video:** `AngelVogState::start_bink_movie_from_install` still called the Bink-1-only
   `resolve_bink1_movie` helper, preventing Beat 4's Bink 2 (`KB2j`) `VO_Ep2_Pt1_01_echo_Angel.bik` from opening via
   `ow-bink2-bridge.exe` + the player's installed `bink2w32.dll`, and `PlayDrawer` passed the caller portrait key
   (`"Angel_Normal"`) instead of deriving the actual dialog movie stem (`"VO_Ep2_Pt1_01_echo_Angel"`).

## Decision

1. **Map-agnostic `PLACED_OWNER_CLASSES` & deduplication (`crates/ow-assets/src/scene.rs`):**
   - Extend `PLACED_OWNER_CLASSES` with `"WillowGame.WillowPopulationPoint"`, `"WillowGame.Perch"`, `"Engine.KActor"`,
     and `"WillowGame.WillowWaterSMActor"` (exact class paths, no bounds loosened).
   - Extend `DEDUPLICATED_OWNER_CLASSES` with `"WillowGame.WillowPopulationPoint"` because `Glacial_Dynamic.upk`
     places duplicate `StaticMeshComponent`s with identical mesh + transform on `WillowPopulationPoint_2`, `_31`, and
     `_67`.
   - `SCENE_CACHE_SCHEMA_HASH` hashes both arrays automatically so stale scene caches rebuild cleanly.
2. **Map-agnostic local-space mesh-particle sign synthesis (`crates/ow-assets/src/scene.rs`,
   `crates/ow-assets/src/movement/sanctuary.rs`, `crates/ow-host/src/main.rs`):**
   - Add `Scene::synthesize_mesh_particle_sign_placements(&mut self, defs, space)` which scans non-hidden
     `Engine.Emitter` actors whose non-default `ParticleSystem` lives under `FX_ENV_Advertisements`, inspects their
     `Emitters[].LODLevels[0]` for `ParticleModuleTypeDataMesh` (`bUseLocalSpace = true`), reads constant initial
     location/rotation/size modules (`ParticleModuleLocation`, `ParticleModuleMeshRotation`, `ParticleModuleSize`), and
     synthesizes static-mesh placements with strict actor-pose and local-offset bounds (`<= 1_000_000.0 uu` world
     location, `<= 50_000.0 uu` local offset, `0.001..=1000.0` scale, non-finite `LookupTable` rejection) plus hard
     synthesis caps (`MAX_SIGN_EMITTERS_PER_SYSTEM = 64`, `MAX_SIGN_CANDIDATES = 1024`,
     `MAX_SYNTHESIZED_SIGN_PLACEMENTS = 512`).
3. **Non-blocking collision classification (`crates/ow-assets/src/movement/level.rs`):**
   - Treat visual/movable placements owned by `"Engine.Emitter"`, `"Engine.KActor"`, and
     `"WillowGame.WillowWaterSMActor"` as non-blocking (`collide = false, block = false`) in `CollisionWorld` so
     particle signs, dynamic physics debris (`BrokenClaptrap_01`), and water surfaces never create immovable static
     walls.
4. **Live Bink 2 Angel VoG wiring (`crates/ow-host/src/angel_vog.rs`, `crates/ow-host/src/early_campaign.rs`,
   `crates/ow-host/src/sim.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/drawer.rs`):**
   - Switch `AngelVogState::start_bink_movie_from_install` from `resolve_bink1_movie` to `resolve_bink_movie` so Bink 2
     (`KB2j`) ECHO movies play live through `ow-bink2-bridge.exe` + installed `bink2w32.dll`, falling back gracefully
     to RMS-animated `Tex_StaticAngelMonitor` when the bridge or DLL is absent/disabled.
   - Propagate `vog_movie_stem` from `ActiveEchoBanner` -> `Snapshot::echo_vog_movie` and derive the movie stem from
     active Wwise dialog or `echo_vog_movie` in `PlayDrawer::sync_from_snapshot`.
5. **Claptrap step-height obstacle probe (`crates/ow-host/src/play.rs`, `crates/ow-host/src/early_campaign.rs`):**
   - Raise `CLAPTRAP_PROBE` from `feet_z + [8, 64] uu` to `feet_z + [36, 76] uu` (strictly above UE3
     `MaxStepHeight = 35 uu`) so Claptrap never snags on stairs or shelter doorway thresholds, and keep
     `steer_escort_step_with_obstacle_avoidance` scoped to Beat 5 outdoor escort while blind-exit traversal follows
     cooked `WillowAIMoveNode`s with `find_blocking_door_for_step` door clearance active.

## Verified vs `UNVERIFIED`

- **Empirically verified against the local Borderlands 2 installation (`Glacial_P`):**
  - `WillowGame.WillowPopulationPoint` extraction yields 6 deduplicated `PrimalBeastDenTop` placements in
    `Glacial_Dynamic.upk` (including all 3 `ref_03` arena ice-pillar den holes, visually confirmed in `ow_ref_03.png`
    and `beat_10_knuckle_dragger_boss.png`).
  - `synthesize_mesh_particle_sign_placements` yields 30 `Part_Welcome` mesh-particle sign parts across `Emitter_2` and
    `Emitter_25` in `Glacial_Dynamic.upk` (visually confirmed in `ow_ref_01.png`).
  - Beat 4 opens `VO_Ep2_Pt1_01_echo_Angel.bik` (`960x540`, `KB2j`, `437` frames) via `ow-bink2-bridge.exe` +
    `bink2w32.dll` and renders live RGBA hologram frames (`live_alpha_max = 207`, visually confirmed in
    `beat_04_angel_vog.png`).
  - Full 12-beat live GPU filmstrip (`real_install_glacial_beats_1_to_12_gold_standard_filmstrip`) and `ORACLE-LIVE-3`
    Static vs Full-Live-Play harness (`real_install_glacial_oracle_live_3_cube_and_240fps_proof`) pass.
- **`UNVERIFIED`:**
  - `PLACED_OWNER_CLASSES` draw-eligibility filters beyond `bHidden` / `HiddenGame` and non-blocking treatment of
    `Engine.KActor` / `WillowGame.WillowWaterSMActor` are host approximations not confirmed inside live
    `Borderlands2.exe`.
  - `Part_Welcome` letter glyph UV tile selection (`ParticleModuleParameterDynamic` per-letter UV index in
    `Mat_SignLetters`) is not yet wired; background and letter quads render with default UV tile 0.
  - `PopPointDef_PrimalDen_JumpDown1`'s interior shadow fogsheet (`Common_Meshes.Fogsheet` /
    `Mati_FogsheetShadowMedium`) is stored on the `PointDef` rather than the `WillowPopulationPoint` instance and is
    not yet synthesized inside the den-hole mouths.
