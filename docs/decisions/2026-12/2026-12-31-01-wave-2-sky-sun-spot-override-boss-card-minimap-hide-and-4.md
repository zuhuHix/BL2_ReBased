## 2026-12-31: Wave 2 — Optional `Sun_spot_brightness` Override, Boss Title-Card Minimap Suppression, Shelter Escort Fix, and 4-Map 100% First-Hour E2E Parity

AI-assisted (Antigravity / Gemini 4 Neon).

Status: Implemented in `crates/ow-host`; automated workspace tests, `ORACLE-LIVE-3` host scoreboard, 12-beat `Glacial_P` gold-standard filmstrip, and all 4 first-hour real-install E2E bots verified; live `Borderlands2.exe` parity on unmeasured paths remains `UNVERIFIED`.

## Context & Findings

1. **`FogParams::sky_sun_spot_brightness` default clobbered cooked `Mati_Sky_*` scalars (`types.rs`, `renderer.rs`, `story_actors.rs`):**
   - Unlike `sky_brightness_override`, `sky_cloud_brightness_override`, and `sky_cloud_cap_opacity_override` (all `Option<f32>` defaulting to `None`), `FogParams::sky_sun_spot_brightness` was a bare `f32` defaulting to `2.0`.
   - `SceneRenderer` and `story_actors` converted any positive finite value into `Sm3FrameUniforms::sun_spot_brightness_override = Some(2.0)`, overriding cooked material instance `Sun_spot_brightness` scalars (`50.0`–`62.5`) on any map or static load without a Matinee `Sun_spot_brightness` track.
   - `FLUTBlenderPixelShader<1>` and `FUberPostProcessBlendPixelShader0200` were cross-checked directly against `GlobalShaderCache-PC-D3D-SM3.bin` and `ORACLE-LIVE-3` telemetry (`passes_telemetry.json`), confirming exact GPU LUT math (`pow(c, MidTones)`).

2. **Minimap remained visible over cinematic boss intro title-card letterbox bars (`impl_drawer.rs`, `impl_play_drawer.rs`):**
   - Visual audit of all 11 captured `Glacial_P` 12-beat gold-standard filmstrip screenshots (`beat_01`..`beat_12`) showed that `beat_10_knuckle_dragger_boss.png` rendered the top-right minimap on top of the black letterbox bar during Knuckle Dragger's cooked `TitleCard` splash.
   - Both the fallback `OverlayRenderer::push_minimap` path and the native `Bl2HudDriver` `show_minimap` feed in `impl_drawer.rs` and `impl_play_drawer.rs` lacked `!boss_card_active && self.hud_booted` guards.

3. **Glacial `ShelterStage` mid-snowfield leash & 4-map E2E bot navigation (`controller.rs`, `glacial_full_playthrough_e2e.rs`, `ice_and_sanctuary_e2e.rs`):**
   - After Claptrap unlocks and opens `glacial_front_door` (`claptrap_opened_front_door == true`), he enters `GlacialEscortStage::ShelterStage` inside Claptrap's Place. Applying the `1,100 uu` mid-snowfield wait leash inside the shelter stalled Claptrap mid-corridor when the player paused near the doorway.
   - In `glacial_full_playthrough_e2e.rs`, Phase 1's opening loop (`4,100` ticks) stopped before `VO_EP1_FOLLOW_GO` (`14.7 s`) completed after Act 1 + Act 2, Phase 2 Stress Test 2a predated the gentle `1,100 uu` mid-snowfield leash, and Phase 3 / Phase 5 off-navmesh walks needed explicit threshold waypoints through `glacial_front_door` and `glacial_crevasse_container`.
   - In `sanctuary_hub_full_e2e_bot`, testing interactive Sanctuary doors ran after climbing onto Zed's raised Health Vendor porch (`z = 3800`, off-navmesh), causing start-node snapping to the Plaza floor (`z = 3620`) behind the porch railing.

## Changes

- **`crates/ow-host/src/render/types.rs`, `renderer.rs`, `story_actors.rs`:** Replaced `FogParams::sky_sun_spot_brightness: f32` with `sky_sun_spot_brightness_override: Option<f32>` (default `None`; legacy Wave-8 fallback globals still default to `2.0`, while compiled SM3 sky shaders keep their cooked material scalar unless Matinee overrides it).
- **`crates/ow-host/src/play/drawer/impl_drawer.rs`, `impl_play_drawer.rs`:** Gated both fallback and Scaleform minimap rendering on `!boss_card_active && self.hud_booted` across both drawer encode paths so boss intro splash cards render clean letterboxed frames with zero stray minimap.
- **`crates/ow-host/src/early_campaign/controller.rs`:** Exempted `GlacialEscortStage::ShelterStage` (post-`claptrap_opened_front_door`) from `player_too_far` (`1,100 uu` mid-snowfield leash) so Claptrap rolls cleanly inside Claptrap's Place to his Eye-Rip stage mark (`UNVERIFIED` live pacing).
- **`crates/ow-host/tests/glacial_full_playthrough_e2e.rs`, `ice_and_sanctuary_e2e.rs`:** Updated Phase 1 opening tick budget (`4,800` ticks), Phase 2 Stress Test 2a leash + catch-up verification, `glacial_front_door` / `glacial_crevasse_container` threshold steps, and moved Sanctuary's interactive Plaza door check ahead of the raised Health Vendor alcove while ranking ground-level doors (`dz <= 96 uu`) first.

## Verification

- **4-Map First-Hour E2E Bots (release, real local BL2 install):**
  - `glacial_full_playthrough_end_to_end_bot`: **22/22 PASS** (`5.18 s`)
  - `real_install_glacial_beats_1_to_12_gold_standard_filmstrip`: **12/12 PASS** (`angel_bink2_live=true`, `barge_gate_opened=true`, `traveled_to_shelf=true`)
  - `southern_shelf_full_playthrough_e2e_bot`: **11/11 PASS**
  - `ice_three_horns_divide_e2e_bot`: **8/8 PASS**
  - `sanctuary_hub_full_e2e_bot`: **9/9 PASS** (`7.99 s`)
- **Visual / `ORACLE-LIVE-3`:** `beat_10_knuckle_dragger_boss.png` visually confirmed with zero minimap over the boss intro title-card letterbox; `ORACLE-LIVE-3` 5-shot scoreboard remains at `SSIM = 0.6525`, `InkIoU = 0.2004`, `BlkCorr = 0.8521`.
- **Standard Repo Gates:** `ctest`, `verify_packages.py`, `crate_edges_test.py`, `decisions_index.py --check`, `leak_gate.py`, and `cargo test --workspace -- --test-threads=1` all run cleanly before merging.
