## 2026-12-31: Wave 3 visual parity — LightShafts ink protection, live Bink 2 Angel VoG, and multi-map HUD/UI audit

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Following Wave 1–2 front-end/menu/loading parity, a 12-screen live GPU visual audit against recorded real-game captures (`local/realgame/oracle_v3_passes/`, `local/realgame/oracle_v1/ref_angel_live.png`, `local/realgame/full_parity_ref/02..11_real_*.png`) and the 12-beat `Glacial_P` filmstrip identified eight concrete visual/UI parity regressions across lighting, Angel VoG holograms, world props, and Scaleform HUD layering.

### Changes

1. **Crepuscular `LightShafts` + `SSAO` calibration (`crates/ow-host/src/lighting.rs`, `crates/ow-host/src/postprocess.rs`, `crates/ow-host/tests/twin_camera_parity_e2e.rs`):**
   - Raised `MAX_LIGHT_SHAFT_BLOOM_SCALE` from `4.0` to `8.0` so cooked `BloomScale = 5.0` on `SouthernShelf_Light` is preserved unclipped, and wired `lights.light_shafts` into `ORACLE-LIVE-3`'s headless pass harness to match `PlayDrawer`.
   - Gated additive light-shaft scatter on foreground depth visibility (`center_vis`) and `(1.0 - ink_alpha)` so sun-clouds keep their luminous warm-white bloom without washing out foreground rocks or `#000000` comic ink outlines, while deepening occlusion darkening (`occ_mul`) and lowering the `SSAO` dark-recess taper (`0.005..0.025` linear).
   - **Verification status:** `ORACLE-LIVE-3` `ref_04` (`SouthernShelf_P`) improved `SkyChr` `0.0212 -> 0.0120`, `RgbMAE` `0.0965 -> 0.0947`, `SSIM` `0.6175 -> 0.6206`, `ShdRat` `6.34 -> 6.49`, while preserving `InkIoU = 0.4833` (`InkP5 = 3.9`); 5-bookmark `final` mean improved to `RgbMAE = 0.0996`, `SSIM = 0.6531`. Host-fitted radial kernel weights and `SSAO` strength remain **UNVERIFIED** against compiled D3D9 shader bytecode.

2. **Live Bink 2 RGBA Angel VoG fast-path & menu suppression (`crates/ow-host/src/angel_vog.rs`, `crates/ow-host/src/play/drawer/impl_drawer.rs`, `crates/ow-host/src/play/drawer/impl_play_drawer.rs`):**
   - Detected pre-baked Bink 2 alpha mattes (`min_a < 250 && max_a > 16`, as decoded from `VO_Ep2_Pt1_01_echo_Angel.bik`) and added a `video_mode = 3.0` fast-path in `eval_angel_vog` that preserves the pre-baked blue/white LED dot-matrix `RGB` and soft hair/head silhouette `A` directly without applying a second mismatched LED grid or luma-keying holes through Angel's eyes, eyebrows, and hair over bright daytime skies.
   - Suppressed `AngelVogPass::encode` on both interactive and screenshot render paths whenever Pause, Inventory/Status, Vendor, or Fast Travel menus are open.
   - **Verification status:** Visually confirmed against `ref_angel_live.png` and `03_real_pause_menu.png` on `beat_04_angel_vog.png`, `01_pause_menu_end.png`, and `10_ffyl_end.png`; cobalt daytime contrast floor and scanline modulation remain **UNVERIFIED** against D3D9 shader bytecode.

3. **Claptrap gun cabinet pistol orientation (`crates/ow-host/src/play/world_impl_a.rs`):**
   - Applied BL2's standard `+90 deg` weapon-local yaw mapping (`-Y` barrel -> socket `+X`, `+X` right -> socket `+Y`, matching `crates/ow-host/src/viewmodel.rs`) to the perched `Ep1_WeaponLocker` `"Item1"` Basic Repeater so the pistol rests cleanly inside the left compartment on top of the scrap pile without clipping the `Y = 0` center metal divider.
   - **Verification status:** Visually confirmed on `beat_07_gun_cabinet_open.png`; general socket-basis parity across all container types remains **UNVERIFIED**.

4. **Scaleform HUD / overlay parity cleanups (`crates/ow-host/src/hud_movie/driver_core.rs`, `driver_sync.rs`, `mod.rs`, `sl2_down_hud_tests.rs`, `crates/ow-host/src/play/drawer/impl_drawer.rs`, `impl_play_drawer.rs`):**
   - Suppressed the duplicate custom `HudToastKind::AreaDiscovery` box whenever native `UI_HUD/HUD.swf` exposes `p1.WorldDiscovery`.
   - Gated fallback 2D `OverlayRenderer::push_world_mission_markers` and the 4-edge red low-health border strip on `!bl2_hud_ready` so native `UI_HUD/HUD.swf` is never cluttered by fallback debug distance labels or non-BL2 viewport frames.
   - Hid bottom-left `p1.health`, `p1.shield`, and `p1.character` during `DownPhase::Downed | DownPhase::BleedingOut` (restoring them on revive), matching `local/realgame/full_parity_ref/11_real_ffyl.png`.
   - Kept first-person arms in unarmed stance until `self.weapons` finishes uploading an active weapon slot, avoiding empty-hand grips during async weapon decode.
   - **Verification status:** Confirmed visually on `10_ffyl_end.png`, `11_southernshelf_live_end.png`, `beat_09_bullymong_combat.png`, and `beat_11_eye_return.png`, and covered by synthetic unit tests (`has_prekeyed_rgba_alpha_distinguishes_bink2_alpha_from_opaque_rgb`, `bl2_hud_state_defaults_and_ffyl_second_wind_sync_handle_present_and_missing_clips`).

### Clean-room & Verification Notes

- Zero game-derived assets, dumps, or decompiler listings are included in this change (`AGENTS.md` Rules 1–2).
- No third-party crate or dependency changes (`Cargo.toml`, `THIRD_PARTY.md`, `LICENSE` untouched).
