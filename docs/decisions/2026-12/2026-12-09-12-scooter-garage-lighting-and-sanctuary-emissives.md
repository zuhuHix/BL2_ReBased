## 2026-12-09: Scooter's garage shadow lighting, dynamic practical lights, and Sanctuary HDR emissive calibration in `ow-host`

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP4` (`lane/vp4-scooter-lighting-and-sanctuary-emissives`).

### Scope

Fixes two Sanctuary visual parity issues in `ow-host`:

1. **Scooter's garage doors and upper fascia wall being pitch black in shadow** (`crates/ow-host/src/render.rs`),
   plus natural indoor/alcove practical dynamic light contribution on both lightmapped and unlightmapped surfaces.
2. **Sanctuary landmark HDR emissive calibration** (`crates/ow-host/src/material.rs` and `crates/ow-host/src/render.rs`)
   for `Rgba16Float` HDR rendering and quarter-resolution Gaussian bloom (Sanctuary `Bloom_Threshold = 1.0`,
   `Scene_TonemapperScale = 1.5`).

No edits were made to `postprocess.rs`, `ink.rs`, `vfx.rs`, `play.rs`, `lib.rs`, `lighting.rs`, `Cargo.toml`,
`Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, or `src/`.

### Root Cause Diagnosis (Installed `Sanctuary_P` Raycast & Lightmap Audit)

Targeted raycasts and lightmap/material inspection against the installed `Sanctuary_P` packages from the spawn view
(`1280x720`, 90 deg FOV, `eye = [655.6, -6348.9, 2870.0]`) established the exact cause:

- **Left & right corrugated garage doors (`InterpActor_42` / `InterpActor_43`, `Env_Interlude.Mesh.GarageDoor`,
  material `Env_Interlude.Materials.Mati_Garage_Door`, `GarageDoor_Dif` average sRGB `[44.4, 43.3, 39.1]`,
  `p_DiffMod = [1, 1, 1]`):** Both are movable `Engine.InterpActor` placements with **`LightMode::None`** (no baked
  lightmap) and front normals `[-0.97, 0.24, 0.01]` / `[-0.99, 0.16, 0.04]` facing away from the sun
  (`dot(N, sun) = -0.510` / `-0.456`). Before this fix they rendered at `RGB = [0.0, 0.1, 0.8]` and `[0.0, 0.0, 0.8]`
  (and `[2.8, 4.4, 6.7]` / `[2.7, 4.7, 8.1]` before VP1).
- **Upper fascia wall behind the "SCOOTER'S" sign (`(80, 160)`):** Unlightmapped **BSP surface**
  (`Prop_SancBuildings.Material.Mati_SancBuild1a`, `wn = [-1.00, 0.00, 0.00]`, `dot(N, sun) = -0.420`), which reads
  `sky_upper` / `sky_lower` directly from `Lighting::from_scene(&lights).to_bsp_uniform()`. Before this fix it rendered
  at `RGB = [1.1, 1.1, 1.8]` (and `[10.7, 16.4, 21.5]` before VP1).
- **Shared lighting collapse in `Lighting::from_scene` (`crates/ow-host/src/render.rs`):** Sanctuary's
  `DominantDirectionalLight_1` decodes `color = [1.0, 0.966, 0.828]`, `brightness = 7.0`, while `SkyLightComponent_1170`
  decodes `upper_color = [0.0987, 0.2428, 0.5542]`, `brightness = 1.0` (CDO default; `Brightness` is absent) and
  `lower_color = [0.6320, 0.5234, 0.4479]`, `lower_brightness = 0.1`. `Lighting::from_scene` normalized by
  `peak = max(sun + sky_upper) = 7.0987` (`exposure = 0.140871`), reducing bare direct `SkyLight` on shadowed
  unlightmapped vertical faces (`LightMode::None`, BSP, Terrain) to `indirect * exposure = [0.0114, 0.0208, 0.0422]`
  (luminance `0.020`, strongly blue-skewed). In contrast, adjacent lightmapped surfaces at the exact same `-X` shadow
  orientation (`Env_Interlude.Mesh.GarageDoorFrame`, `Env_Interlude.Mesh.Column`, `prop_signs.ScootersGarageSign`)
  carried baked multi-bounce `EnvironmentLightmap` + `DominantBouncemap` indirect radiance of `indirect * exposure =
  0.55..1.58`, rendering cleanly at `RGB = [69..110]`.
- **Dynamic practical light suppression (`crates/ow-host/src/render.rs`):** `fs_main` previously soft-compressed
  `dynamic_sum` before applying `exposure` (`dyn_soft = dynamic_sum / (1 + 0.5 * dynamic_sum)`, capping at `2.0`),
  multiplied by `dyn_weight = 0.15` on lightmapped surfaces, and then multiplied by `exposure = 0.140871`, capping all
  128 `StaticLightCollectionActor` lights combined to `<= 0.042` post-exposure on lightmapped interiors.

### What Changed

- **Outdoor GI hemisphere calibration (`crates/ow-host/src/render.rs`):**
  - Added `calibrate_outdoor_gi_hemisphere` in `Lighting::from_scene` (**UNVERIFIED** clean-room approximation of
    UE3's `DynamicLightEnvironmentComponent` / `IndirectLightingCache` multi-bounce sky + sunlit ground irradiance):
    computes `exposure` from raw `sun + raw_upper` so all baked lightmaps remain untouched (`0.140871` on Sanctuary),
    and when `sun` luminance is positive and `raw_upper` / `raw_lower` fall below `MIN_SKY_UPPER_SUN_RATIO` (`0.46`)
    or `MIN_SKY_LOWER_SUN_RATIO` (`0.34`) of `sun` luminance, adds only the missing sun-proportional bounce deficit
    tinted by the scene's own sky/ground colours blended with sunlight. Zero-sun (night/indoor) maps and already-bright
    sky lights are left bit-for-bit untouched.
  - Because `BspRenderer` (`to_bsp_uniform`) and `TerrainRenderer` (`to_terrain_uniform`) consume `Lighting::sky_upper`
    and `Lighting::sky_lower`, this single fix simultaneously restores shadowed detail on movable `InterpActor` garage
    doors (`LightMode::None`), the BSP upper fascia behind Scooter's sign, and shadowed terrain slopes without washing
    out sunlit facades.
- **Post-exposure dynamic practical lights & HDR emissive roll-off (`crates/ow-host/src/render.rs`):**
  - Moved dynamic light soft compression into post-exposure radiance space (`dyn_exposed = dynamic_sum * exposure`,
    `dyn_soft = dyn_exposed / (1 + 0.35 * dyn_exposed)`) and raised `dyn_weight` to `0.45` on lightmapped surfaces and
    `1.0` on unlightmapped surfaces (**UNVERIFIED**) so Scooter's garage bay spots, Roland's HQ teal practicals, and
    Moxxi's lights contribute naturally without blowing out.
  - Relaxed the emissive soft roll-off denominator factor from `0.25` (cap `4.0`) to `0.15` (cap `6.67`, **UNVERIFIED**)
    so calibrated neon signs, string bulbs, and holographic consoles cross the HDR bloom threshold (`1.0`) cleanly.
- **Sanctuary landmark HDR emissive recipes (`crates/ow-host/src/material.rs`):**
  - Calibrated all five `INSPECTED_SCENE_RECIPES` entries against the measured non-black linear brightness of their
    decoded `Sanctuary_P` textures (**UNVERIFIED**):
    - `Prop_Signs_02.Materials.Mat_SanctuaryMoxxis`: `[4.20, 0.55, 1.35]` (magenta-pink neon bloom over R-dominant
      `SanctuaryMoxxis_Mask`).
    - `Prop_Carnival.Materials.Mati_LightStrips_01`: `[4.80, 3.80, 2.40]` (warm carnival strip glow compensating for
      `LightStrip_Comp`'s low linear mean).
    - `Prop_Wiretech.MAT_WireXMasWhite`: `[4.00, 2.48, 1.12]` (warm amber bulb glow matching the 4x round-4 calibration
      in `SANCTUARY_SCENE_IMPORT_GAPS.md`).
    - `Prop_Electronics.Materials.Mat_WorldMap`: `diffuse_tint = [0.28, 0.85, 0.95]`, `emissive_color = [0.55, 2.40, 3.20]`
      (crisp cyan-teal holographic table compensating for R-heavy `WorldMap_Comp`).
    - `Prop_CustomizationMachine.Materials.Master_CharacterCustomization`: `[0.36, 3.20, 4.40]` (cyan energy swirl glow;
      `CM_Mat` keeps its package `p_EmissiveScale = [0.373, 16.152, 18.089]`).

### Verification

- **Automated unit & GPU tests (Rust, Temurin JDK 21, `0` warnings, rebased onto `origin/main` `397637b10`):**
  - `cargo test -p ow-host --locked -j 8`: `457 passed; 0 failed; 58 ignored`.
  - `cargo test --release -p ow-host --locked -j 8 --lib render::tests -- --ignored --test-threads=1 --nocapture` (with
    `OW_BL2_ROOT` set): `15 passed; 0 failed`, `0` `wgpu` validation errors.
- **Measured `Sanctuary_P` spawn frame before vs. after (1280x720, 90 deg FOV, with BSP + dynamic lights + post-process):**
  - Left garage door box (`InterpActor_42`, `LightMode::None`, `x=95..225, y=280..365`): `RGB [1.9, 1.6, 2.0]` (pre-P4) -> `[48.2, 42.6, 43.1]` (with P4 `#1053`).
  - Right garage door box (`InterpActor_43`, `LightMode::None`, `x=315..410, y=290..365`): `RGB [7.4, 5.7, 5.7]` (pre-P4) -> `[52.3, 46.0, 46.5]` (with P4 `#1053`).
  - Upper fascia BSP wall box (`Mati_SancBuild1a`, `x=65..95, y=145..175`): `RGB [1.1, 1.1, 1.8]` (pre-P4) -> `[37.1, 31.0, 30.9]` (with P4 `#1053`).
  - Sunlit right-hand building facade box (`x=1005..1035, y=205..235`): `RGB [213.5, 203.9, 195.5]` -> `[213.6, 204.0, 195.5]` (preserved).
- **Static & record checks:**
  - `python tests/crate_edges_test.py`: passed.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: passed.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: passed.
- **Real-game parity:** Not run in the original game on this lane (no `bl-sdk` session).

### UNVERIFIED Items

- `MIN_SKY_UPPER_SUN_RATIO` (`0.46`), `MIN_SKY_LOWER_SUN_RATIO` (`0.34`), the sky/ground GI bounce tint blend weights,
  the post-exposure dynamic light compression (`0.35`) and `dyn_weight` (`0.45` / `1.0`), the emissive soft roll-off
  factor (`0.15`), and all five `INSPECTED_SCENE_RECIPES` HDR emissive colours and diffuse tint are clean-room host
  visual calibrations (**UNVERIFIED** in the running game).
