## 2026-12-31: Wave 11 — FFYL dialogue subtitle anti-collision shift and in-game Pause Options flat backdrop

AI-assisted (Antigravity / Gemini 4 Neon).

### Why

Live GPU audit of Fight For Your Life / Death Cam (`local/scratch/wave11_audit/w11_02_death_cam_end.png`) and Pause -> Options compositing found two visual polish gaps:

1. **Dialogue subtitles collided directly through the red FFYL skull and `"GET A KILL TO REVIVE"` bar:** Normal gameplay subtitles anchor at `SUBTITLE_BOTTOM_Y = 572.0` (`y = 546..572`), which sits right across the lower edge of `p1.ffyl` (`y ~ 480..575`) when `DownPhase` is `Downed`, `BleedingOut`, or `Respawning`.
2. **In-game Pause -> Options submenu omitted the flat full-viewport Pause dim backdrop:** `Bl2OptionsMovieDriver::sync_options` hides `menu.pauseMenuDeco` so `Menumap` Front-End Options stays transparent, so `WindowedUiLayer::encode_pause_or_options` did not composite `cached_pause_backdrop` behind `UI_Options.Options` when entered from the in-game Pause Menu.

### What changed

- `crates/ow-host/src/hud_movie/mod.rs`, `driver_core.rs`, `driver_sync.rs`, `story_a1_hud_tests.rs`:
  - Added `SUBTITLE_FFYL_BOTTOM_Y = 464.0`, `SUBTITLE_FFYL_MIN_TOP_Y = 396.0`, and `subtitle_box_y_for_text_height_ffyl(text_height_px, ffyl_active)` (100% bit-identical to `subtitle_box_y_for_text_height` when `ffyl_active == false`; shifts subtitles cleanly above `p1.ffyl` and outside `Hud3dWarp`'s bottom-corner warp regions when `ffyl_active == true`).
  - Tracked `subtitle_ffyl_active` in `HudLastPushed` so steady frames keep 0 AVM1 churn while entering/exiting FFYL repositions active subtitles immediately.
  - Added synthetic test `ffyl_shifts_dialog_subtitle_above_skull_bar_clear_of_hud_warp_and_restores_on_revive`.
- `crates/ow-host/src/play/ui_layer.rs`: In `encode_pause_or_options`, composite `cached_pause_backdrop` flat behind `encode_options` when `pause_options_open` is active (leaving `Menumap` Front-End Options transparent).

### Verification status

- **Confirmed visually on live GPU (`local/scratch/wave11_after/01_ffyl_subtitle_v2_end.png`):** Active dialogue subtitles sit flat and crisp cleanly above the FFYL red skull and `"FIGHT FOR YOUR LIFE!"` bar with zero overlap and zero `Hud3dWarp` corner distortion.
- **Confirmed on live GPU (`local/scratch/wave11_audit/`):** New-U hyperspace wormhole tunnel (`w11_01_new_u_tunnel_end.png` vs `13_real_new_u_tunnel.png` / `13b_real_new_u_tunnel_late.png`) and Glacial opening intro (`w11_03_glacial_intro_t3_end.png`, `w11_04_glacial_intro_t12_end.png`) render cleanly at parity.
- **UNVERIFIED:** Exact real-game vertical offset of dialogue subtitles during FFYL in `Borderlands2.exe`.
