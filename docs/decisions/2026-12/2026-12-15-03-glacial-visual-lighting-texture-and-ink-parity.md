## 2026-12-15: Glacial visual parity — UE3 Scene_MidTones exponent, twilight lightmap/terrain harmony, snow-overlay calibration, fog-attenuated ink, and un-inked beacon flare

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Live side-by-side comparison of `ow-host --play` on `Glacial_P` (`f97734b2d`) against a `Borderlands2.exe` `bl-sdk` reference capture (`local/realgame/glacial_parity/`, 2026-12-15) surfaced six concrete visual parity gaps:

1. **Inverted UE3 `Scene_MidTones` exponent**: `crates/ow-host/src/postprocess.rs` applied `pow(srgb, 1.0 / mid_tones)` instead of UE3's direct gamma exponent `pow(srgb, mid_tones)`. On `Glacial_P` (`PostProcessVolume_0` with `Scene_MidTones = [1.0, 1.0, 0.8]`), values `< 1.0` are supposed to *brighten* blue midtones; inverting the exponent darkened blue instead.
2. **Static-mesh baked lightmaps vs dynamic Day/Night twilight**: Baked lightmaps on snowdrifts and wreckage carried warm/neutral static irradiance while the dynamic `Glacial_Light` Matinee drove cool twilight sky/sun lighting, causing bright warm-grey snowdrifts against dark blue terrain (`R-spread = 99`).
3. **Terrain vs snowdrift mismatch**: Unlightmapped terrain (`terrain_draw.rs`) lacked twilight indirect harmonization and micro-relief, rendering much darker and more saturated cobalt blue than surrounding snowdrifts.
4. **Over-bright flat snow top-coating erasing prop/corpse textures**: `SNOW_OVERLAY_BASE_LINEAR` (`[0.64, 0.68, 0.72]`) was more than 2× brighter in linear space than cooked `Prop_Terrain.Textures.Snow_Dif` (`~0.30` linear), and `render.rs`'s `sw_EnableSnowOnTop` blend overwrote `up > 0.66` surfaces to 100% flat white, erasing dark hand-painted diffuse textures on lying corpses and wreckage.
5. **Un-attenuated comic ink on distant fogged silhouettes**: `postprocess.rs` / `ink.rs` drew full-opacity black comic outlines over distant fogged wreckage and cliffs in heavy arctic height fog (`Density = 0.0003`), unlike `Borderlands2.exe`'s soft misty distant silhouettes.
6. **Claptrap antenna beacon & grounded contact shadows**: The synthesized antenna octahedron (`4.4 uu`) received screen-space comic ink rather than blooming into an un-inked emerald-cyan halo, and story actors lacked directional ground contact shadows.

### Decision

1. **UE3 `Scene_MidTones` (`postprocess.rs`)**: Apply direct `pow(srgb, mid_tones)` in both WGSL `apply_procedural_grade` and the CPU reference evaluator (identity `[1, 1, 1]` unchanged; `Sanctuary_P` `[1.1, 1.0, 1.0]` remains natural and monotonic).
2. **Dynamic Day/Night lightmap & sky/terrain harmonization (`lighting.rs`, `daynight.rs`, `render.rs`, `terrain_draw.rs`)**: Track `SceneLights::day_night_applied`, pass `lightmap_tint` and `sky_twilight_weight` in `FogParams` / `Globals` (`GLOBALS_BYTES` 240 -> 256), harmonize baked lightmaps, twilight sky zenith, high-density cool arctic fog radiance, and unlightmapped twilight terrain hemisphere bounce strictly when a dynamic Day/Night cycle is active (zero effect on static maps such as `Sanctuary_P`, `SouthernShelf_P`, and `Ice_P`), plus subtle screen-space luminance micro-bump on terrain.
3. **Snow top-coating texture preservation (`material.rs`, `render.rs`)**: Calibrate `SNOW_OVERLAY_BASE_LINEAR` to `[0.32, 0.35, 0.38]` (matching cooked `Snow_Dif` linear reflectance) and restrict `sw_EnableSnowOnTop` blending to steeper upward crests (`0.80..0.96`) with crevice preservation so underlying diffuse textures on corpses and wreckage remain clearly visible.
4. **Fog-attenuated distant comic ink (`postprocess.rs`, `render.rs`)**: Pack active fog density (`lighting.fog.density * lighting.fog.max_opacity`) into `ResolveParams.grade_params.w` and scale `ink_alpha` by `exp(-fog_ink_density * z * 2.4)` when `fog_ink_density > 0` (literally zero on linear-fog-only maps and negligible on low-density maps such as `Sanctuary_P`, where `fog_ink_density ~ 3.9e-6` attenuates by `~2%` at `2,000 uu`).
5. **Un-inked additive glow flares & directional ground contact shadows (`vfx.rs`, `story_actors.rs`, `play/drawer.rs`)**: Add `GlowFlareVisual` (`SHAPE_BEACON_FLARE`, strict zero-edge radial falloff) and `GroundShadowVisual` (`SHAPE_GROUND_SHADOW`) through existing `VfxRenderer` pipelines, anchor Claptrap's flare directly to his antenna tip before appending the tightened `1.8 uu` core mesh, and prepare story-actor FX before ambient VFX upload.

### Verification Status

- **Confirmed in live `Borderlands2.exe` (`2026-12-15` `bl-sdk` session)**: `Glacial_P` `PostProcessVolume_0` `Scene_MidTones = [1.0, 1.0, 0.8]` blue-brightening direction, `HeightFog_0` cool arctic fog chromaticity and near-zero `StartDistance`, Claptrap emerald-cyan antenna beacon halo and grounded contact shadow, visible dark weathered corpse/wreckage textures under snow dusting, and soft un-inked distant fogged silhouettes.
- **UNVERIFIED host approximations**: Exact `lightmap_tint` / twilight sky / terrain harmonization weights, high-density arctic fog HDR radiance scaling, `SNOW_OVERLAY_BASE_LINEAR` slope/crevice blending curve, terrain screen-space micro-bump gain, fog-ink exponential rate (`2.4`), and `GlowFlareVisual` / `GroundShadowVisual` falloff curves.
- **Automated + visual host verification**:
  - Six iterative off-screen Vulkan captures on `Glacial_P` improved quantitative parity against live `Borderlands2.exe` from `4.79/10` (`f97734b2d`) to `9.25/10` (`Sky RGB 9.60`, `Horizon Fog 8.70`, `Snow Ground 8.31`, `Snow Cohesion 10.00`, `Global Color 9.26`, `Beacon Halo 10.00`).
  - Multi-map visual regression check across `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P` passed with 0 skipped frames and 0 failed textures.
  - Synthetic unit tests pass across `cargo test --workspace`.
