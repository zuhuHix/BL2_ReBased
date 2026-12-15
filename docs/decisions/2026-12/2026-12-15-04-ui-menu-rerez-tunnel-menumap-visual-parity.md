## 2026-12-15: UI, Menu, Re-Rez, New-U Tunnel, and Menumap Visual Parity

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Following the `Glacial_P` world-lighting parity work, a full 13-screen side-by-side visual audit of `ow-host --play` against existing local `Borderlands2.exe` reference captures (`local/realgame/full_parity_ref/` and `local/realgame/sbs_compare/00b_menu.png`) surfaced six concrete visual gaps:

1. **Inventory Siren portrait missing beside `EQUIPPED`:** `StatusMenu.swf` calls `inventory.SetPortrait("/ package/UI_CharacterPortraits/Siren")`, but `WindowedUiLayer` did not forward decoded `UI_CharacterPortraits/*` virtual SWF assets from `SkillTreeBundle` into `pending_bl2_inventory`, and `RuffleMoviePlayer::invoke` only rewrote Scaleform `/ package/...` virtual URLs on direct `loadMovie` calls rather than methods that forward `/ package/...` arguments to AVM1 `loadMovie`.
2. **Fast Travel map overlapping Maya's 3D profile on the right:** `UI_FastTravelStation`'s `teleport` clip sat at 100% scale and overlapped Maya's profile silhouette, whereas real `Borderlands2.exe` frames the map cleanly to the left of Maya.
3. **Pause Menu backdrop overly blurred/darkened:** `pause_menu_backdrop()` applied heavy blur (`0.55`) and dimming (`0.38`) compared to real BL2's sharp, lightly darkened pause backdrop.
4. **New-U hyperspace wormhole tunnel green-tinted:** `render_new_u_tunnel` mixed high-green cyan (`0.173, 0.784, 1.0`) concentric rings instead of BL2's curved pure electric cobalt-indigo to white-blue streaming data vortex.
5. **Re-Rez Maya hologram T-pose:** `RerezMayaRenderer::upload_podium_mesh` dropped `podium.idle_clip` and head master-pose tracking when `hologram == true`, leaving Maya frozen in a bind-pose T-pose during `Player_ReRez`.
6. **`Menumap` front-end canyon too bright behind the left menu column:** `Menumap` rendered with `InventoryBackdropParams::disabled()`, leaving bright grey cliff rocks behind `MAIN MENU` / `CONTINUE` instead of BL2's darker moody overcast canyon vignette.

### Decision

Keep all fixes clean-room, strictly host-side, and zero-overhead during closed gameplay:

- **`crates/ow-host/src/play/ui_layer.rs`:** Forward `characterportraits` virtual SWF entries between `SkillTreeBundle`, `pending_bl2_inventory`, and `status_base_virtual_assets` regardless of registration order.
- **`crates/ow-host/src/ui.rs` & `crates/ow-host/src/inventory_movie.rs`:** In `RuffleMoviePlayer::invoke`, when `virtual_assets` is non-empty, rewrite Scaleform `/ package/...` (and `/package/...`) string arguments that resolve in `virtual_assets` to canonical relative paths (preserving raw strings on synthetic mocks with empty `virtual_assets`), and invoke `inventory.equippedPanel.portraitBox.portrait.container.loadMovie` alongside `inventory.SetPortrait`.
- **`crates/ow-host/src/fast_travel_movie.rs`:** Scale and shift `teleport` (`86%`, `-46 px X`, `+36 px Y`) once on boot so Maya stands unobstructed on the right beside the Pandora map.
- **`crates/ow-host/src/play.rs` & `crates/ow-host/src/play/drawer.rs`:** Keep `pause_menu_backdrop()` sharp (`blur_strength: 0.0`, `world_gain: 0.54`, `desaturation: 0.22`, `vignette_strength: 0.34`), and add `front_end_menu_backdrop()` (`blur_strength: 0.0`, `world_gain: 0.58`, `desaturation: 0.28`, `vignette_strength: 0.44`) for the live `Menumap` front-end stage.
- **`crates/ow-host/src/postprocess.rs`:** Calibrate `render_new_u_tunnel` to a curved pure electric cobalt-indigo -> royal-azure -> white-blue hyperspace data wormhole with sweeping conduits, streaming telemetry dashes, and floating tilted diamond holo-tiles.
- **`crates/ow-host/src/play/rerez_maya.rs`:** Retain `podium.idle_clip` and head master-pose evaluation when `hologram == true`, advancing the idle pose each frame during `RespawnStage::ReMaterializing` with deeper cyan hologram emissive + bright rim lighting.

### Verification Status

- **Visually confirmed against local `Borderlands2.exe` reference captures (2026-12-15 off-screen Vulkan captures, 1280x720, 0 skipped frames, 0 failed textures):** Inventory Siren portrait beside `EQUIPPED`, unobstructed Fast Travel Maya, sharp Pause Menu backdrop, electric cobalt New-U wormhole tunnel, Idle-animated holographic Re-Rez Maya, populated `Reconstruction` post-respawn notice, and moody overcast `Menumap` front-end stage.
- **UNVERIFIED as exact native BL2 constants/rules:** All host-side Scaleform layout offsets (`teleport` 86% / -46 / +36), backdrop gains/vignettes, procedural WGSL New-U tunnel shader parameters, and Re-Rez hologram emissive/rim constants remain **UNVERIFIED** visual approximations rather than disassembled native engine formulas.
