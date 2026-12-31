## 2026-12-31: Wave 12 & 13 — Bullymong den hole caps, outdoor shadow depth, concave ECHO visor, Badass Rank card, curved HUD notices, and New-U tunnel/ReRez parity

AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** for host shader/camera/UI tuning against a live `bl-sdk` session; `WillowPopulationPoint.PointDef` attachment placement (`StretchyOffset` math) verified structurally against cooked `Glacial_Dynamic.upk` (`< 1e-3 uu` exact match on `WillowPopulationPoint_2`, `_31`, `_67`), and world lighting verified against recorded `ORACLE-LIVE-3` captures (`ref_01`–`ref_05`).

## Summary of Changes

1. **Bullymong den black hole interiors (`crates/ow-assets/src/scene.rs`):**
   - Added `Loader::place_population_point_def_attachments` (invoked in both `level` and `level_unscanned`) so placed `WillowGame.WillowPopulationPoint` actors instantiate unbaked `StaticMeshComponent` attachments declared on their `PointDef` (`WillowGame.WillowPopulationPointDefinition`, such as `Common_Meshes.Fogsheet` / `Common_Meshes.FogSheets.Mati_FogsheetShadowThick` on `PopPointDef_PrimalDen_JumpDown1` and `PopPointDef_PrimalDen_Walk`).
   - Meshes already owned directly by the actor (e.g. Lightmass-baked `PrimalBeastDenTop`) are skipped to guarantee zero duplicate geometry; component translations shift by `-StretchyOffset` (exact structural oracle on `Glacial_Dynamic.upk`).
   - Mixed `"pop_point_def_attachments_v1"` into `SCENE_CACHE_SCHEMA_HASH` so on-disk scene caches auto-invalidate.
   - **Verified structurally** on `Glacial_Dynamic.upk` and visually on `ORACLE-LIVE-3` `ref_03` (`ow_ref_03_final.png`: all 3 wall den openings drop from pale sky-blue `(57, 103, 165)` to pitch black `(2..10, 4..17, 6..26)`).

2. **Outdoor shadow contrast & SkyLight irradiance calibration (`crates/ow-host/src/render/types.rs`):**
   - Scaled cooked `SkyLight` hemisphere irradiance by `RAW_SKYLIGHT_IRRADIANCE_SCALE = 0.55` in `Lighting::from_scene` and `Lighting::with_daynight_sample` (**UNVERIFIED** host calibration) to prevent blue `SkyLight` double-lifting shadowed snow/rock troughs on top of baked Lightmass indirect bounce while lifting `exposure = 1 / peak` on sunlit terrain.
   - Improved **every** `ORACLE-LIVE-3` metric across all 5 shots (`ref_01`–`ref_05`):
     - Mean `dLuma`: `0.0111 -> 0.0016`
     - Mean `SSIM`: `0.6546 -> 0.6579` (`ref_01` `0.7656`, `ref_03` `0.7154`, `ref_04` `0.6285`, `ref_05` `0.5963`)
     - Mean `RgbMAE`: `0.0990 -> 0.0977`, `LumaMAE`: `0.0896 -> 0.0882`, `SkyChr`: `0.0512 -> 0.0502`, `InkIoU`: `0.1995 -> 0.2049`
     - Mean `ShdRat(OW/R)`: `5.22/5.63 -> 5.58/5.63` (`ref_01` `2.08 -> 2.24`, `ref_03` `2.44 -> 2.52`, `ref_04` `6.49 -> 6.99`).

3. **Curved HUD side-popup wrapping & clean cash deduction (`crates/ow-host/src/ui.rs`, `crates/ow-host/src/play/ui_layer.rs`, `crates/ow-host/src/hud_movie/driver_sync.rs`):**
   - Added `Hud3dWarp::gameplay_with_popups(training_active, cash_active)` extending the 5-region gameplay visor warp with transient `+25 deg` left (`p1.training` Reconstruction panel) and `-22 deg` right (`p1.slotmachine` / `p1.moneyRemoval`) homography regions only while those popups are active (**UNVERIFIED** host calibration; leaves default 5-region subtitle/bootup clearance invariants intact).
   - Switched `p1.moneyRemoval` from `"ganked"` (death-gank skull icon) to `"in"` for normal cash deductions / New-U reconstruction fee, matching `15_real_respawn_cost_panel.png`.

4. **Concave ECHO holographic visor, Status Menu backdrop shadowing, Maya framing, and Badass Rank card (`crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/inventory_scene.rs`, `crates/ow-host/src/challenges_movie.rs`):**
   - Flipped `apply_inventory_backdrop` from convex barrel framing with hard vertical side bars to BL2's concave cylindrical holographic projector visor (pinched inward at top/bottom center, flaring toward all 4 corners, soft cyan projector wings, subtle 3 px scanlines, and floating bokeh light dots; **UNVERIFIED** host approximation).
   - Tuned `DEFAULT_INVENTORY_WORLD_GAIN = 0.40`, `DEFAULT_INVENTORY_VIGNETTE = 0.54`, `DEFAULT_INVENTORY_BLUR = 0.18` so the world behind Status menus stays darkened and legible like `06..10_real_status_*.png`.
   - Refined `InventoryMayaStage` defaults (`screen_x = 0.845`, `head_top_screen_y = 0.155`, `distance_cm = 228.0`, `yaw_deg = 212.0`, `exposure = 0.94`; **UNVERIFIED**).
   - Replaced Ruffle's 5.3x vertically stretched `bonusStats.bkgd` (`Sprite 74` Scale-9 gradient artifact) with a crisp AS2 dark-navy beveled card (`__ow_bonus_bkgd` at depth `-16382`), hid stray `carrotPanel`, bumped bonus-stat text to `size="14"`, and lightened disabled `NO TOKENS AVAILABLE` text (`#8FA8BE`; **UNVERIFIED**).

5. **New-U Hyperspace Wormhole Tunnel & Re-Materializing Station Framing (`crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/down.rs`, `crates/ow-host/src/play/rerez_maya.rs`, `crates/ow-host/src/anim/gpu.rs`):**
   - Replaced the bright white radial starburst in `render_new_u_tunnel` with a monotonic single-throat curving deep-cobalt/ultramarine wormhole featuring dark concentric throat rings, fine telemetry circuit dashes, and hollow-outlined rotating square hologram tiles (**UNVERIFIED**).
   - Pulled `rerez_camera_pose` back (`forward_dist = 395 -> 360`, `cam_z_offset = 122`, `target.z = +64`) to frame Maya's full body and boots on the circular rotunda floor beside the New-U kiosk, removed the pale cyan ghost wash on materialized lower geometry (`emissive_color = [0.0, 0.015, 0.045]`), added a jagged vertical electric-blue digistruct build edge in `anim/gpu.rs`, and replaced the full-screen arrival wash with a localized electric-blue floor aura and rising outlined digital voxel squares (**UNVERIFIED**).
