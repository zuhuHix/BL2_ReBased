## 2026-12-09: Post-process shadow-crush fix, shared ink depth stencil, and half-res bilateral SSAO

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P4` (`lane/p4-postprocess-perf-and-shadow-lift`).

### Scope

Fixes the VP1 dark-shadow crush regression in `crates/ow-host/src/postprocess.rs` and optimizes fullscreen GPU
post-process bandwidth in `crates/ow-host/src/ink.rs` and `crates/ow-host/src/postprocess.rs` without changing any
public API signatures or touching any other crate/module.

No edits were made to `render.rs`, `material.rs`, `lighting.rs`, `vfx.rs`, `play.rs`, `Cargo.toml`, `Cargo.lock`,
`THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, or `src/`.

### What Changed

1. **VP1 Shadow-Crush Fix (`crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/postprocess/tests.rs`):**
   - **Shadow-preserving ACES filmic toe (`aces_filmic`):** Keeps Narkowicz ACES midtone contrast and smooth HDR
     highlight rolloff (`> 1.0`), while smoothly blending a `0.78x` linear shadow slope over `[0.0, 0.08]` linear via
     `smoothstep(0.0, 0.08, v)` so dark shadows retain `~0.71..0.85` slope instead of Narkowicz ACES's `0.214x` dark-toe
     crush (`UNVERIFIED`).
   - **Linear-space smooth-toe `Scene_Shadows` grading (`apply_procedural_grade`):** Replaced hard sRGB subtraction
     `clamp((srgb - pp.shadows.rgb) / range, 0.0, 1.0)` (which clipped every pixel below `srgb = 0.025` to pure black
     under Sanctuary's `Scene_Shadows = [0.025; 3]`) with a strictly monotonic, zero-dead-zone linear-space soft toe
     `lin - s_pos * (lin / (lin + k)) - s_neg` (`k = max(s_pos * 2.5, 0.08)`), normalized by
     `max(high_lights - s_top, 0.08)` so `1.0` maps cleanly to `1.0` while `Scene_MidTones`, `Scene_HighLights`,
     `Scene_Desaturation`, and 256x16 3D LUT grading remain smooth (`UNVERIFIED`).
   - **Gentle dark-shadow SSAO attenuation (`fs_resolve`):** Scales SSAO darkening by
     `mix(0.35, 1.0, smoothstep(0.002, 0.06, hdr_luma))` so sunlit/midtone crevices keep full contact grounding while
     already-dark recesses (overhangs, garage doors) retain subtle contact shading without crushing to pure black
     (`UNVERIFIED`).
   - Added CPU mirror `eval_tonemap_and_grade_rgb` (using `ow_core::num::pow_f32`) plus CPU & GPU tests verifying
     Sanctuary's decoded `PostProcessSettings` (`shadows = [0.025; 3]`, `mid_tones = [1.1, 1.0, 1.0]`,
     `tonemapper_scale = 1.5`).

2. **Comic Ink Shared Depth Stencil & Sobel Guards (`crates/ow-host/src/ink.rs`):**
   - Factored `ink_reconstruct_normal_from_depths` out of `ink_reconstruct_normal` (keeping `ink_reconstruct_normal`
     intact for standalone callers) so `compute_bl2_ink_alpha` preloads the shared 3x3 ring (`8` depth loads) and
     2nd-ring cardinals (`4` depth loads) once and reuses them across `n_c` and all four cardinal neighbors (`n_l`,
     `n_r`, `n_t`, `n_b`), loading only the `3` unique outer taps per active cardinal neighbor.
   - Cuts `compute_bl2_ink_alpha` `scene_depth` `textureLoad`s from **`48` max** (`8` + `5 x 8` overlapping normal
     reconstructions) down to **`0`** (sky / `strength <= 1e-4` / `z >= 5600 uu`), **`12`** (`3800..5600 uu` or
     saturated silhouette early-out), **`18`** (when forward normal creases saturate `>= 0.56`), and **`24` worst-case**
     with mathematically identical view-space normal reconstruction (`UNVERIFIED`).
   - Guarded the `Rgba16Float` `ink_load_luma` color Sobel reads behind
     `if (detail_fade > 1e-3 && detail_weight > 1e-4 && base_edge < max_possible_detail && base_edge * strength < max_alpha)`,
     eliminating eager `select(..., ink_load_luma(...))` loads on sky neighbors and skipping `l_c` when all 8 3x3
     neighbors are valid (`0` extra `scene_color` loads past `~1800 uu`, when `detail_weight <= 1e-4`, or on strong
     depth/normal edges; `8` loads down from `9` on close interior pixels).

3. **Half-Resolution Reverse-Z SSAO + Depth-Aware 2x2 Bilateral Upsample (`crates/ow-host/src/postprocess.rs`):**
   - Moved the 8-tap symmetric paired reverse-Z SSAO kernel out of full-res `fs_resolve` into a dedicated half-res
     (`(w/2).max(1) x (h/2).max(1)`) `Rg16Float` pass (`fs_ssao_half`, `SSAO_TARGET_FORMAT`) storing
     `(ao, linear_z)` (`0.0` sentinel for sky) — cutting SSAO depth evaluation to `1/4` pixel count (`2.25` equiv
     full-res depth loads/px vs `8.0` previously) and skipping the entire pass when `!hdr_enabled || ssao_strength <= 1e-4`.
   - Added `sample_ssao_bilateral` in `fs_resolve`: 4 L1-cached half-res `Rg16Float` `textureLoad`s weighted by spatial
     bilinear proximity and linear-depth similarity (`tol = max(z_c * 0.05, 8.0)` uu) with sky rejection (`z > 1e-3`),
     bypassed completely for sky pixels, `ssao_strength <= 1e-4`, or `z_c >= 2800 uu`.
   - Combined `fs_resolve` worst-case `textureLoad` count drops from **`67`** (`2` center + `8` SSAO depth + `48` ink
     depth + `9` ink color) to **`38`** on close interior pixels (`2` center + `4` `Rg16Float` half-res SSAO + `24`
     ink depth + `8` ink color), **`30`** at mid-range (`1800..3800 uu`), **`18`** at far (`3800..5600 uu`), and **`2`**
     on sky pixels.

### Verification

- **Static & record checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK` (verified after commit).
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings` (verified after commit).
- **Automated unit & synthetic GPU tests (`ow-host`, Temurin JDK 21 on `PATH`):**
  - `cargo test -p ow-host --locked -j 8`: `455 passed; 0 failed; 56 ignored` (0 warnings).
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 postprocess::tests ink::tests render::tests --skip sanctuary_spawn_frustum_culling_and_state_dedup_report`:
    `15 passed; 0 failed` (0 `wgpu` validation errors), including:
    - Sanctuary shadow-lift GPU readback (`Rgba8UnormSrgb`, `shadows = [0.025; 3]`, `mid_tones = [1.1, 1.0, 1.0]`,
      `tonemapper_scale = 1.5`):
      - `0.005` linear -> `sRGB8 [19, 13, 13]` (vs crushed `[4, 3, 3]` / `[0, 0, 0]` under VP1)
      - `0.015` linear -> `sRGB8 [36, 29, 29]`
      - `1.5` emissive (`1.091` linear after `SceneRenderer` rolloff) -> `sRGB8 [242, 241, 241]`
      - `3.0` emissive (`1.714` linear after `SceneRenderer` rolloff) -> `sRGB8 [248, 248, 248]`
      - Dark recessed crevice (`0.005` + half-res SSAO `0.34`, no ink) -> `sRGB8 [18, 12, 12]`
    - Odd, degenerate, and HD target sizes `(1, 1)`, `(63, 65)`, `(1280, 720)`, `(1920, 1080)` plus SSAO-off and
      HDR-off skip paths: `0` `wgpu` validation errors.
- **Real-game parity:** Not run in the original game on this lane.

### UNVERIFIED Items

- All shadow-preserving ACES toe parameters (`0.78x` linear slope, `[0.0, 0.08]` smoothstep blend), linear-space
  `Scene_Shadows` soft-toe knee (`max(s_pos * 2.5, 0.08)`), dark-shadow SSAO luminance attenuation (`[0.35, 1.0]` over
  `[0.002, 0.06]`), half-resolution `Rg16Float` SSAO bilateral depth tolerance (`max(z_c * 0.05, 8.0)`), and comic ink
  shared-stencil / Sobel thresholds remain **UNVERIFIED** clean-room host visual approximations awaiting live
  `Borderlands2.exe` comparison.
