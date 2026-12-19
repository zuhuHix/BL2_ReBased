## 2026-12-19: Glacial_P parity loops 4–11 — compiled D3D9 shader math, cooked assets, IrrelevantLights sun occlusion, Matinee tracks, and native HUD parity

AI-assisted (Antigravity / Gemini 4 Neon). Visual grading assisted by GPT-6.3 Astra (`xhigh`) and Gemini 4 Neon (`xhigh`).

## Context

Following Loop 3 (`5.8 / 10`), four read-only asset-first and binary-first reverse-engineering passes inspected
the user's locally installed Borderlands 2 packages (`Glacial_P.upk`, `Glacial_Dynamic.upk`, `Glacial_Light.upk`,
`Startup.upk`, `UI_HUD/HUD.swf`, `WillowMenu.int`), compiled D3D9 SM3 shader caches
(`GlobalShaderCache-PC-D3D-SM3.bin`, `RefShaderCache-PC-D3D-SM3.upk`), and UnrealScript bytecode via
`research/script_disasm.py`. Loops 4 through 11 replaced host heuristics with those cooked assets and compiled
shader formulas across disjoint parallel branches on `lane/glacial-parity-loop-11`.

## Decision

Integrate Loops 4–11 into `main` on top of Loop 3 (`06f1555a1..HEAD`):

1. **Compiled D3D9 Post-Process, Ink & Foreground Viewmodel Isolation (`postprocess.rs`, `ink.rs`, `render.rs`,
   `anim/gpu.rs`, `play/drawer.rs`):**
   - Implement exact compiled `UberPostProcess` (`Tonemapper_Customizable`, post-tonemap `FLUTBlender` on
     256x16 LUTs, `exp2(-3*luma)` bloom attenuation, exact sRGB-to-linear decode) and 8-tap one-sided
     relative-depth Willow world ink (`FEdgeDetection`).
   - Isolate first-person viewmodel depth (`@group(0) @binding(8) var vm_depth_tex`, adding
     `TextureUsages::TEXTURE_BINDING` to `SkinnedMesh::depth_view` and forwarding `arms.depth_texture_view()`
     from `PlayDrawer`) so world SSAO, sky exposure, and background contours never bleed onto Maya's hand or
     pistol, and run two-sided `FForegroundEdgeDetection` over viewmodel depth.
   - Replace the legacy `5.5x` fog-ink erase and `0.35` floor with a smooth distance dissolve (`1,050..2,350 uu`)
     that keeps combat/boss silhouettes crisp while softening distant mountains and wreckage ribs into mist, and
     calibrate always-on gameplay `Vignette_Gray` corner falloff (gated off on menus and FFYL).
2. **Cooked UE3 Lighting, `IrrelevantLights` Sun Occlusion, `OverrideVertexColors` & `Mat_FrozenLake`
   (`lightmap.rs`, `draw.rs`, `lighting.rs`, `material.rs`, `render.rs`):**
   - Decode `StaticMeshComponent.IrrelevantLights` (`ArrayProperty` of 16-byte `Guid`) against the level's
     `DominantDirectionalLightComponent.LightGuid`, setting `ShadowMode::Occluded` (`visible = 0.0`) on indoor
     sun-occluded placements (`1,172` in `Glacial_P`, `2,380` in `Sanctuary_P`, `0` overlap with `ShadowMap2D` /
     `ShadowMap1D`), and gate twilight-tinted `c1_lin` dominant bounce and un-exposed near-range twilight
     `HeightFog` HDR blue excess on short-range indoor meshes while keeping distant horizon mist and static
     daylight maps (`Sanctuary_P`) invariant.
   - Switch `FLightMap2D` to sRGB decode + `c1`-only dominant lightmap tinting, implement quadratic SkyLight
     hemisphere (`(0.5 +/- 0.5*N.z)^2`), remove unverified `RimShader_Color`, upload cooked
     `OverrideVertexColors` via `@location(15) Uint32x4`, and implement world-tiled `Ice_Nrm` + parallax
     fracture contrast + normal/glaze-modulated Fresnel on `Mat_FrozenLake`.
3. **Skinned Creature Shading, Claptrap Eye & Opening Camera (`anim/gpu.rs`, `anim/arms.rs`, `story_actors.rs`,
   `story_cast.rs`):**
   - Match `FGPUSkinVertexFactory` quadratic SkyLight / Phong shading without fake rim, fix `Master_Creature`
     horizontal `p_Masks` UV split + `srgb = true`, fix twilight story-actor `HeightFog` exposure/luminance
     inflation so Knuckle Dragger & Monglets retain crisp dark contrast at boss-card distance, and darken
     Claptrap's outer `Mati_ClapTrapLensScripted` bezel with a centered outward-normal pinpoint cyan iris flare.
   - Sample the cooked `Camera` bone on `ClaptrapIntro` (`ArmsLayer::active_intro_camera_delta`) with
     pitch-guard fallback and wake-up blend-out.
4. **Cooked Boss Title Cards, Matinee Tracks & Combat Rules (`titlecard_textures.rs`, `world/matinee.rs`,
   `world/matinee/track.rs`, `early_campaign.rs`, `loadout.rs`, `weapon.rs`, `viewmodel.rs`, `ai.rs`,
   `play.rs`, `play/drawer.rs`, `scene.rs`):**
   - Decode real cooked `Prop_TitleCard_02` graphic-novel boss intro textures (`Tex_TCNames_*`,
     `Tex_TCBackgrounds_*`, `Tex_TCBackground`, `Master_TCTextOverlay` `8*G^8` patch, `Master_TitleCard`
     `Tiling_Smoke_Scroller_256_Dif` dissolve) live from the user's installed UPKs/`Textures.tfc` (zero game
     assets in repo), paired with `InterpData_1` `Camera2` (`50 deg -> 45 deg`) framing and clean left/right
     title-vs-boss separation.
   - Add real Matinee decoders for `InterpTrackSlomo`, `Fade`, `ColorScale`, `AnimControl`, `AkEvent`,
     `FloatMaterialParam`, `SeqVar_ObjectList`, `InterpGroupAI`, and `MatineeRuntime::active_director_camera_state`.
   - Eliminate duplicate Glacial combat ownership (`WorldEncounterDirector` strips story-owned Glacial spawns),
     freeze combat during boss cards, load cooked `Init_EnemyHealth` / `Init_EnemyNonWeaponDamage` / cylinder
     radii / quadruped `Head` & `Neck` crit spheres, wire cooked Pistol `KickData` + `ViewModelSway` + `0.2 s`
     linear ADS, and decode `BodyComposition` switch-trees + `Hands_Siren` `"Weapon"` / cabinet pistol sockets.
5. **Native `UI_HUD/HUD.swf` Waypoints, Subtitles & Reload Prompt (`hud_movie.rs`, `overlay.rs`, `ui.rs`,
   `play/ui_layer.rs`):**
   - Drive native `UI_HUD/HUD.swf` `"objective clip"` (`_root.WorldSpaceClip.SubPanel`) 3D waypoint diamonds and
     `p1.reload` (`Sprite 568` + `WillowMenu.int` `ToolTipsKB_Reload` / `ToolTipsKB_OutOfAmmo`).
   - Defeat `p1.reload` Frame 2's queued `DoAction` overwrite (`"$<StringAliasMap:...>"` -> lone `$`), avoid
     double brackets on already-bracketed `.int` tokens, dismiss `p1.init` trailing raw white fly-in shapes
     (`Shape 892`, `F435..F476`) cleanly after the progress bar finishes, and fit single-line size-22 timed
     paginated subtitles cleanly below `p1.init`.

## Verification

- **Automated repository gates:** Full workspace `ctest`, `tools/verify_packages.py`, `cargo build --workspace`,
  `cargo test --workspace`, `tests/crate_edges_test.py`, `tools/decisions_index.py --check --baseline origin/main`,
  and `tools/leak_gate.py --range origin/main..HEAD` run and recorded on the PR.
- **Visual validation (9 live 1280x720 Vulkan captures on RTX 5070 Ti, monotonic xhigh visual grading):**
  - Loop 2 `5.0 / 10` -> Loop 5 `7.1 / 10` -> Loop 7 `8.0 / 10` -> Loop 8 `8.6 / 10` -> Loop 9 `8.8 / 10` ->
    Loop 10 `9.2 / 10` -> **Loop 11 `9.3 / 10`** (`Lighting 9.5`, `Materials 9.1`, `Characters 9.4`,
    `Viewmodels 9.0`, `HUD 9.5`, `Boss & Combat 9.5`; graded **READY TO MERGE TO `main`**).
- **Verified vs `UNVERIFIED`:**
  - Confirmed against local installed packages and compiled shaders: `UberPostProcess` / `FLUTBlender` /
    `FEdgeDetection` / `FLightMap2D` / quadratic SkyLight equations, `IrrelevantLights` GUID matches
    (`1,172` Glacial / `2,380` Sanctuary), `OverrideVertexColors` layout, `Prop_TitleCard_02` textures &
    `InterpData_1` tracks, `HUD.swf` `p1.reload` / `p1.init` / `"objective clip"` clips, and spawn-overlook
    visual comparison against captured `Borderlands2.exe` spawn frames (`02`–`05`).
  - Remains `UNVERIFIED` against a live running `Borderlands2.exe` session: mid-level scenes `02`–`08` (no
    live `bl-sdk` session was authorized during this run), all host fog-ink/vignette/near-fog/`Mat_FrozenLake`
    calibrations, and Bink 2 Angel ECHO video decoding (requires a maintainer `THIRD_PARTY.md` dependency
    decision).
