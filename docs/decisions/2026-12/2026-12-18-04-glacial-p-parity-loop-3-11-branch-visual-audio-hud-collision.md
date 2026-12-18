## 2026-12-18: Glacial_P parity loop 3 — 11-branch visual, audio, HUD, collision, and movement integration

AI-assisted (Antigravity / Gemini 4 Neon). Visual grading assisted by Claude Opus 5.5.

## Context

After Loop 2 (`06f1555a1`, visual baseline `5.0 / 10`), six read-only reverse-engineering and visual-audit
passes identified concrete cooked-package, shader, HUD, collision, viewmodel, and audio root causes across
`Glacial_P` / `Glacial_Dynamic` / `Startup.upk` / `Audio_Banks.pck`.

## Decision

Integrate 11 file-disjoint Wave 1 branches plus Wave 2 live host wiring on `lane/glacial-parity-loop-3`:

1. **Collision, doors, and `GenericButton` (`ow-assets/src/movement/level.rs`, `scene.rs`, `ow-host/src/doors.rs`):**
   - Respect cooked `UseSimpleBoxCollision = False` when `per_poly_fallback` is enabled so hollow doorways
     (`HyperionContainerDoorway`, `BugBuildingsCap_01`, `ComShipRib*`, `BarrensRockBridge`) emit per-poly LOD0
     brushes while keeping `CollisionOptions::walk_default()` bit-identical.
   - Preserve template `StaticMeshComponent.Materials` and both `ButtonRed` + `ButtonGreen` bulbs on
     `GenericButton` (`WillowInteractiveObject_258`), toggled via `DoorTransformUpdate` on gate unlock.
   - Match cooked `Glacial_Dynamic` Matinee door motions (`BugBuildingsDoor` downward slide, `FlyntMainGate`
     upward slide, `NewHavenDoor` lateral slide + `GenericSign_02` inset, `DropshipDoorFront` + hidden
     `CollisionCube` blocker) and exclude non-colliding `HyperionContainerDoor` debris.
2. **Skeletal materials, snow/lightmaps/ink, and VFX (`story_cast.rs`, `anim/gpu.rs`, `story_actors.rs`,
   `loot_meshes.rs`, `terrain_draw.rs`, `material.rs`, `render.rs`, `postprocess.rs`, `ink.rs`, `daynight.rs`,
   `ambient_vfx.rs`, `vfx.rs`):**
   - Reject reflection/skybox cubemap parameters (`P_SimpleReflect`) when resolving skeletal diffuse textures,
     parse cooked `FMaterialResource` texture references, raise `LOOT_CONTAINER_MIP_CAP` to `512`, bind
     per-slot normal/mask textures and `Master_Creature` 3-zone palettes, and enforce opaque reverse-Z
     depth-write + skinned height fog + `RimShader_Color`.
   - Reduce terrain micro-bump noise, calibrate twilight snow/spindrift and fine snowflakes, guard pitch-black
     billboard quads, upgrade `daynight.rs` to UE3 cubic Hermite tangents, wire `DayNightSample.sky_time_of_day`,
     and expose `SceneRenderer::encode_with_backdrop_and_viewmodel` so first-person arms & weapons render in
     `SCENE_HDR_FORMAT` (`Rgba16Float`).
3. **Native Boss Intro Card, HUD gating, minimap, and localization (`localization.rs`, `tactical_map.rs`,
   `overlay.rs`, `hud_movie.rs`, `ui.rs`, `play/ui_layer.rs`, `app.rs`):**
   - Ingest `Startup.upk` into `MapTextCatalog` before map packages (`Icon_DefaultUse`, `Icon_DefaultPickUp`,
     `Icon_DefaultTalk`) and extract runtime `AIPawnBalanceDefinition.PlayThroughs[0].DisplayName` +
     `Prop_TitleCard_02` texture paths.
   - Render a native 2x supersampled `$WillowCompact` / `$WillowBody` slanted vector Boss Intro Title Card
     inside `UI_HUD/HUD.swf` (`_root.__ow_boss_card`, hiding `p1._visible` and bypassing `Hud3dWarp`), with
     100% opaque matte-black letterbox bars and `InterpData_1` phased choreography (`1.40 / 4.65` flavor beat).
   - Raise `Hud3dWarp` bottom `y0` to `555.0` so `p1.init` no longer shears, add `-20 deg` / `-25 deg`
     top-right minimap/mission tilt, gate pre-ECHO HUD chrome & Level < 5 action skill icon, wire native
     minimap `"enemy dot"` / `"coop1"` / mission icons + progressive fog-of-war, fix subtitle space, and fix
     `Grab::Refused` cursor-grab retries.
4. **Viewmodels, weapon feel, movement, loot, grenades, health-gate, Claptrap story, and audio (`anim/arms.rs`,
   `viewmodel.rs`, `weapon.rs`, `loadout.rs`, `mover.rs`, `play/input.rs`, `loot.rs`, `projectiles.rs`,
   `lighting.rs`, `down.rs`, `early_campaign.rs`, `audio/cues.rs`, `play.rs`, `play/drawer.rs`):**
   - Wire live-confirmed `ForegroundFOV` (`45/50/60 deg`), cooked `PlayerViewOffset`, vertical-tangent
     `AimedFov`, `ow-combat` `AccuracyPool`/`Kick`, `0.30 s`/`0.70 s` melee timing, `1700/+270/-800` grenade
     ballistics, `PhaselockLight` ramp, Stage 15 health-gate protection, crouch/stair-smooth/`WalkBob`/fall-damage
     primitives, settled walk-over auto-pickup, dynamic `WillowAIMoveNode` `PreviousNodes` Claptrap pathing,
     double-VO guard, and bank-verified `Ak_Play_Mus_MainMenu_100` / combat stems / `PM_Snow` Jump+Land+Run.

## Verification

- **Automated tests:** `python tests/crate_edges_test.py` 21/21 OK; `cargo test -p ow-assets` 233 passed / 0 failed;
  `cargo test -p ow-host --lib -- --test-threads=1` 1,165 passed / 0 failed; `cargo build --release -p ow-host` OK.
- **Visual validation (7 live 1280x720 Vulkan captures on RTX 5070 Ti, graded by Claude Opus 5.5):**
  - Loop 3 overall grade **5.8 / 10** (up from `5.0 / 10`), identifying concrete Loop 4 follow-up orders
    (aurora sky-band fog regression, skinned ambient sky-floor cobalt shift, single-line white subtitle band &
    `+50 XP` clearance, `UNVERIFIED` fallback subtitle suppression, relative lightmap warmth, Bullymong pile
    texture diagnostics, and pistol receiver socket inspection).
- **Verified vs `UNVERIFIED`:** Cooked package layouts, `Startup.upk` prompts, `AIPawnBalanceDefinition`
  display names, `InterpData_1` timings, and `Audio_Banks.pck` event resolution are verified against the local
  install; all host visual/shading/timing calibrations remain `UNVERIFIED` against a live `Borderlands2.exe`
  session.
