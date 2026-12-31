## 2026-12-30: Pre-Fog World EdgeDetection Order, Placeholder Gun Block Removal, and Opening-Stage Escort Fixes

AI-assisted (Antigravity / Gemini 4 Neon)

## Context

Visual inspection of `03_angel_t11.png` and `ORACLE-LIVE-3` `ref_01_final.png` vs `ref_01_nooutline.png` after `83ee7cced` surfaced three concrete parity defects:

1. **Distant comic-ink outlines stamped `#000000` over fogged mountains:** Pixel-level measurement on `ORACLE-LIVE-3` `ref_01_final.png` vs `ref_01_nooutline.png` proved that real Borderlands 2's distant glacier cliff outlines have misty icy-blue color (`mean RGB = [94.8, 111.2, 137.1]`, `p10 = 94.0`, `median = 101.7`) while near foreground silhouettes remain pure `#000000` (`p10 = 0.0`, `median = 0.0`). Running `EdgeDetection` after `HeightFog` (`post_fog_edge_apply`) stamped jet-black bars over fogged ridges (`p10 = 2.3`).
2. **Legacy lane-H4 placeholder grey gun block and pre-ECHO fallback HUD bars:** In `overlay::rects_first_person`, missing 3D viewmodel arms fell back to the old lane-H4 grey `BODY`/`BARREL` rectangles, and `PlayDrawer` emitted fallback health bars and minimap even while `hud_booted == false` during pre-ECHO `Glacial_P` wake-up.
3. **`Glacial_P` forward-sprint escort soft-lock and `SouthernShelf_P` Phase 2 raider check:** Sprinting far past `SnowfieldRidge1`/`SnowfieldRidge2` to Claptrap's Place Front Door caused `pl_to_goal < ct_to_goal` to evaluate false (because the player was farther past `ridge1` than Claptrap was behind it) and left `SnowfieldRidge1`/`SnowfieldRidge2` unlatched, stalling Claptrap before `glacial_front_door`. In `southern_shelf_e2e.rs`, Phase 2 checked for zero visible `liars_berg_bandit_*` `story_actors` even though `play/combat.rs` projects each live `WorldEncounterDirector` raider once into `story_actors` for skeletal rendering.

## Decision

1. **Move world `EdgeDetection` strictly before `HeightFog` (`crates/ow-host/src/render/renderer.rs`, `crates/ow-host/tests/wave_polish_e2e/wave41_pass_order_translucents_e2e.rs`):**
   - Schedule post-opaque passes as `BlendedModulateDecals` -> `PreFogWorldEdgeApply` (`pre_fog_edge_apply`) -> `FullscreenHeightFog` -> `SceneColorDepthCopy` -> `BlendedTranslucentAndAdditive` -> `PostInkTranslucentHook`.
   - Near silhouettes (`z < fog_start`) remain `#000000`; distant glacier ridges and buildings naturally receive `HeightFog` inscattering; translucent/additive sheets (`BorealisMesh` aurora, glass, smoke, particles) remain unaffected by background depth edges.
2. **Remove the legacy grey placeholder gun block from first-person HUD and gate pre-ECHO fallback HUD (`crates/ow-host/src/overlay.rs`, `crates/ow-host/src/play/drawer/impl_drawer.rs`):**
   - `overlay::rects_first_person` no longer falls back to `rects`/`rects_with_hud`'s grey `BODY`/`BARREL` gun block (preserving `overlay::rects` for its H4 unit tests).
   - `PlayDrawer` gates fallback status bars and fallback minimap on `self.hud_booted`, matching BL2's clean pre-ECHO opening in `Glacial_P`.
3. **Add real-install identity LUT assertion for `FLUTBlenderPixelShader<1>` (`crates/ow-host/src/global_sm3.rs`):**
   - Assert that GPU-baked `FLUTBlenderPixelShader<1>` with default `PostProcessSettings` matches the exact identity `256x16` ramp within `<= 2/255` across corners and midpoint.
4. **Harden `Glacial_P` escort progression and `SouthernShelf_P` Phase 2 raider uniqueness (`crates/ow-host/src/early_campaign/controller.rs`, `crates/ow-host/src/early_campaign/glacial.rs`, `crates/ow-host/tests/glacial_full_playthrough_e2e.rs`, `crates/ow-host/tests/southern_shelf_e2e.rs`):**
   - Use a forward half-space dot product (`dot(player - ct, goal - ct) > 0`) in `player_is_ahead_of_claptrap` so the `1,100 uu` leash still pauses when the player lingers behind Claptrap but never stalls when the player sprints far ahead.
   - Forward-latch `SnowfieldRidge1`/`SnowfieldRidge2` when the player reaches `Signpost` or `FrontDoor` (or within `220 uu` XY of `glacial_front_door`), eliminating the Front Door soft-lock.
   - Update `southern_shelf_e2e.rs` Phase 2 to assert unique, non-duplicated visible raider projections (`<= 3`, zero duplicate ghost actors).

## Verified vs `UNVERIFIED`

- **Verified against `ORACLE-LIVE-3` captures, cooked packages, and automated suites:**
  - `ORACLE-LIVE-3` 5-shot `final` scoreboard: `SSIM` `0.6503 -> 0.6525` (`ref_01`: `0.7562 -> 0.7634`, `parity_oracle.py` `0.7907`, `final` SSIM now exceeds `nooutline` `0.7625`), `InkIoU` `0.1586 -> 0.2004` (`ref_01`: `0.0550 -> 0.0985`, `ref_03`: `0.0700 -> 0.1749`, `ref_04`: `0.4273 -> 0.4878`), `BlkCorr` `0.8476 -> 0.8521`.
  - Visual inspection of re-captured `03_angel_t11.png`, `ow_ref_01_final.png`, `beat_04_angel_vog.png`, and `beat_05_escort_and_indoor.png`: zero placeholder grey gun boxes, zero pre-ECHO fallback HUD bars/minimap, misty blue fogged glacier outlines matching real BL2, and Claptrap opening `glacial_front_door` into Claptrap's Place.
  - Real-install `FLUTBlenderPixelShader<1>` identity LUT verified exact (`0/255` delta across all 6 tested samples).
  - Real-install `southern_shelf_full_playthrough_e2e_bot`: **11/11 invariants PASSED**; `ice_three_horns_divide_e2e_bot`: **8/8 invariants PASSED**.
  - Repo gates: `ctest`, `tools/verify_packages.py`, `tests/crate_edges_test.py`, `tools/decisions_index.py --check`, `tools/leak_gate.py --staged`, and `cargo test --workspace` all green.
- **`UNVERIFIED` against live `Borderlands2.exe`:**
  - Pre-fog `Modulate` decal interaction with `HeightFog`, `220 uu` door-proximity escort latch tolerance, and live interactive `Borderlands2.exe` session confirmation remain `UNVERIFIED`.
