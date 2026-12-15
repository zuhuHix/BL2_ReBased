## 2026-12-15: Live `Glacial_P` multi-layer height fog, sky-horizon blending, atmospheric materials, VFX, and Claptrap emissive parity

AI-assisted (Antigravity / Gemini 4 Neon). Lane `REAL-PARITY-FOG-VFX` (`lane/real-parity-fog-sky-vfx`).

### Problem and scope

A live `Borderlands2.exe` `bl-sdk` observation session on `Glacial_P` (Windshear Waste, 2026-12-15) identified why `ow-host` fog, horizon transitions, atmospheric materials, world particle VFX, and Claptrap's visual accents still diverged from the running game:

1. **Multi-layer simultaneous `HeightFogComponent` + Kismet activation:** In live `Glacial_P`, two `Engine.HeightFogComponent` layers are simultaneously active: `Glacial_P.HeightFog_0.HeightFogComponent_0` (which is cooked `bEnabled = false` in `Glacial_P.upk` and enabled at runtime by Kismet, with `Density = 0.0003`, `StartDistance = 0.0`, `LightBrightness = 1.0`, cool arctic blue `LightColor`) and `Glacial_Light.HeightFog_0.HeightFogComponent_0` (`bEnabled = true`, distant start distance, lower density, cool arctic blue), while `Glacial_Light`'s `ExponentialHeightFogComponent` stays `bEnabled = false`. `SceneLights::read` previously kept only the first statically enabled `HeightFogComponent` and discarded the second layer.
2. **True UE3 classic height-fog slab and sky-dome horizon blending:** Classic UE3 `HeightFogComponent` applies uniform optical density below `z = Height` rather than exponentially exploding density below `Height`, and tapers off above `Height`. In addition, `render.rs` bypassed height fog completely on `Pass::Sky`, producing a hard dark-teal cut line between distant glacier silhouettes and the lower sky dome instead of dissolving smoothly into the arctic fog.
3. **Cool snow ground bounce:** `Lighting::from_scene` blended warm desert `DEFAULT_GROUND_GI_TINT` into low-brightness `SkyLight.LowerBrightness` bounce on unlightmapped snow geometry, adding a muddy brown tint where live `Borderlands2.exe` shows cool arctic-blue snow shadows.
4. **Atmospheric and glacial FX materials:** Non-black `Common_Meshes.FogSheets.Mat_Fogsheet` instances were skipped alongside black shadow fogsheets; `Env_Glacial.Materials.Mat_Aurora` (`AURORA_MASTER`) rendered as a harsh opaque grey-white band instead of soft luminous cyan-mint additive aurora; `FX_Shared_Mesh.Materials.Mat_VolumetricLightCone` was unhandled alongside `Mat_LightConeMod`; and `Prop_Glacier.Materials.Mat_FrozenLake` read greenish-grey instead of frosted glacial ice.
5. **Live-active `Glacial_P` emitters, fire barrels, snowfall, and Claptrap emissive accents:** Active wreckage fires (`Part_Fire_Body_Eyes`), placed interactive fire barrels (`GD_FireBarrel.IO_FireBarrel`), dripping oil/melting icicles (`Part_OilDripContinuous`, `Part_IcicleMelt_OneOff`), and frost shimmer (`Part_IceCracks`) were unclassified or outside the local emitter culling range; snowfall and blowing snow gusts were too faint; and Claptrap's eye lens (`Mati_ClapTrapLensScripted`) and antenna tip lacked bright cyan-mint HDR emissive bloom.

### What changed

1. **Multi-layer `HeightFog` + Kismet toggle detection (`crates/ow-host/src/lighting.rs`, `lighting/tests.rs`):**
   - Added `HeightFog.kismet_activated: bool`, `MAX_HEIGHT_FOG_LAYERS = 4`, and `SceneLights.height_fogs: Vec<HeightFog>` while keeping `SceneLights.height_fog: Option<HeightFog>` populated with the primary layer for backwards compatibility.
   - Collected all enabled `Engine.HeightFogComponent` and `Engine.ExponentialHeightFogComponent` layers across persistent and streaming levels, sorted deterministically (nearer `start_distance`, higher `density`, `level`, `path`) and capped at 4.
   - Added runtime detection for persistent-level `HeightFogComponent`s with `bEnabled = false`, `Density > 0`, and a persistent-level Kismet sequence (`SeqAct_Toggle` / `SeqAct_Interp` / `SeqVar_Object`) referencing a `HeightFog` actor, recording them with `kismet_activated = true`.
   - Verified `SkyLightToggleable` (`Engine.SkyLightComponent`) decoding with a tagged-property fallback when `DefStore` class metadata is absent in synthetic packages.
2. **True UE3 slab height fog, dual-layer evaluation, sky-horizon fog, and cool snow GI (`crates/ow-host/src/render.rs`, `terrain_draw.rs`, `bsp_draw.rs`, `render/tests.rs`, `terrain_draw/tests.rs`):**
   - Extended `FogParams` with `is_slab`, `extinction_distance`, and optional `secondary: Option<FogLayerParams>`, packing dual-layer fog uniforms across world (`GLOBALS_BYTES = 240`), terrain (`TERRAIN_FRAME_UNIFORM_BYTES = 240`), and BSP (`LIGHTING_UNIFORM_BYTES = 176`) shaders while preserving existing `FogParams` constructors and CPU mirrors.
   - Evaluated classic `HeightFogComponent` (`is_slab == true`) as uniform density below `fog_height` with a smooth `900 uu` taper band above `fog_height` and `extinction_distance` clamp, compositing primary and secondary layers analytically without altering single-layer `Sanctuary_P` fog.
   - Applied height fog along the view ray (`32_000 uu` effective horizon distance) inside `Pass::Sky` when fog is active, leaving `fog_max == 0.0` (fog disabled) strictly untouched.
   - Added `calibrate_outdoor_gi_hemisphere_with_fog` so maps with cool lower sky or bright cool fog preserve cool arctic bounce instead of blending warm `DEFAULT_GROUND_GI_TINT`, while warm/desert/Sanctuary maps retain warm ground bounce.
3. **Atmospheric and glacial FX materials (`crates/ow-host/src/material.rs`, `material/tests.rs`, `render.rs`):**
   - Kept black/zero-opacity `Common_Meshes.FogSheets.Mat_Fogsheet` shadow cards (`Mati_FogsheetShadowThick`) skipped (`DiffuseSource::None`), while routing non-black luminous fogsheets (`Color > 0.001 && Opacity > 0.0`) to `FX_Shared_Gradients.Textures.Round_Sphere_Dif` in `Blend::Translucent` with radial luminance-as-alpha conversion in `render.rs` so cards have soft edges.
   - Added `FX_Shared_Mesh.Materials.Mat_VolumetricLightCone` alongside `Mat_LightConeMod`, resolving `FX_Shared_Gradients.Textures.Volumetric_Spotlight_Dif` in `Blend::Additive` (`TwoSided`).
   - Rendered enabled `Env_Glacial.Materials.Mat_Aurora` (`AURORA_MASTER`, `p_EnableAurara > 0`) as soft `Blend::Additive` pale cyan-mint (`[0.36, 0.78, 0.98] * 0.55`) while keeping disabled daytime aurora suppressed.
   - Applied a cool icy diffuse tint (`[0.74, 0.88, 0.98]`) to `Prop_Glacier.Materials.Mat_FrozenLake`.
4. **Live-active `Glacial_P` particle emitters, fire barrels, and snowfall (`crates/ow-host/src/ambient_vfx.rs`, `vfx.rs`):**
   - Classified `Part_Fire_Body_Eyes` / `fire_body` / `firebarrel` / `burning` as `AmbientEmitterKind::FireFlame` (preserving `sky_fire`/`skybox_fire`/`explosion` exclusions), raised `FireFlame` cull range to `5500 uu`, added rising warm alpha smoke wisps alongside HDR flames and embers, and dynamically discovered placed `WillowInteractiveObject` fire barrels (`InteractiveObjectDefinition` matching `FireBarrel`) at `z + 55 uu * scale`.
   - Added `AmbientEmitterKind::Drip` + procedural WGSL teardrop shape `AmbientQuadShape::Drip` (`SHAPE_DRIP = 14.0`) for `Part_OilDripContinuous` and `Part_IcicleMelt_OneOff`, and classified `Part_IceCracks` as subtle `BlowingSnow` frost shimmer.
   - Raised snowfall visibility (`DEFAULT_SNOWFALL_INTENSITY = 0.90`, `SNOWFLAKE_MAX_COUNT = 140`, `SNOW_GUST_MAX_COUNT = 44`, `MAX_AMBIENT_QUADS = 768 <= MAX_VFX_QUADS`) while leaving `Sanctuary_P` (`snowfall_intensity == 0.0`) unchanged.
5. **Claptrap HDR cyan eye lens and antenna beacon (`crates/ow-host/src/story_actors.rs`):**
   - Assigned HDR cyan emissive (`[0.30, 2.20, 2.40]`) to Claptrap eye lens slots (`Mati_ClapTrapLensScripted`, etc.) without falling back to the yellow body diffuse when a lens slot has no diffuse texture.
   - Appended a compact HDR cyan-mint antenna beacon octahedron (`[0.28, 2.40, 2.55]`) bound to Claptrap's tip-most `*antenna*` bone when no dedicated antenna emissive material slot is present on the mesh.

### Verification and status

- **Confirmed in live `Borderlands2.exe` (`Glacial_P` `bl-sdk` session, 2026-12-15, prior to this implementation lane):**
  - Both `Glacial_P.HeightFog_0.HeightFogComponent_0` (Kismet-activated at runtime from static `bEnabled = false`) and `Glacial_Light.HeightFog_0.HeightFogComponent_0` are simultaneously enabled in `Glacial_P`, while `Glacial_Light`'s `ExponentialHeightFogComponent` is disabled.
  - Lower sky dome and distant glaciers dissolve smoothly into the arctic ice-blue fog without a hard horizon seam; snow shadows read cool blue rather than brown; wreckage fires (`Part_Fire_Body_Eyes`), fire barrels (`GD_FireBarrel.IO_FireBarrel`), oil/icicle drips, ice cracks, snowfall/blowing snow, and Claptrap's glowing cyan eye and antenna beacon are visibly active.
- **UNVERIFIED host approximations (not yet re-verified in a live `Borderlands2.exe` comparison capture after this change):**
  - The Kismet-toggle persistent-fog heuristic on non-`Glacial_P` maps (confirmed only on `Glacial_P`; other maps may toggle `HeightFog` only later in gameplay).
  - The `900 uu` slab taper band, dual-layer optical-depth compositing, `32_000 uu` sky-horizon ray length, cool snow ground GI tint (`[0.74, 0.92, 1.32]`), material recipes (`Mat_Fogsheet` radial luma-as-alpha, `Mat_Aurora` additive tint, `Mat_VolumetricLightCone`, `Mat_FrozenLake` icy tint), procedural WGSL snowfall/spindrift/drip/fire-smoke sizes and alphas, and Claptrap's HDR eye/antenna emissive constants and synthetic antenna beacon geometry.
- **Automated synthetic checks (Windows, Temurin JDK `21.0.13+9`):**
  - `cargo build --workspace --quiet`: exited `0` (0 warnings).
  - `cargo test --workspace -- --quiet`: **6,360 passed / 0 failed / 165 ignored** across **48 suites** (`ow-host --lib`: **1,065 passed / 0 failed / 108 ignored**, including new synthetic tests in `lighting/tests.rs`, `render.rs`, `material.rs`, `ambient_vfx.rs`, `vfx.rs`, and `story_actors.rs`).
  - `cargo clippy -p ow-host --all-targets --no-deps -- -D warnings`: **0 warnings** on all added/edited lines across the owned files (pre-existing workspace clippy lints outside this lane's scope remain on untouched files).
  - `python tests/crate_edges_test.py`: **21 passed / 0 failed** (`OK`).
  - `python tools/verify_packages.py --reader target/debug/ow-package.exe`: **9/9** core packages match decoded bytes, counts, and export fields; **3,339/3,339** class bodies exact.
  - `python tools/decisions_index.py --check --baseline origin/main`: `OK` (`1 added, 0 edited`).
  - `ctest`: not run (`build/` absent in this worktree; no C++ files modified).
