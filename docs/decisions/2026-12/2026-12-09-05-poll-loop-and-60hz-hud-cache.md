## 2026-12-09: Poll loop for uncapped frames and 60 Hz cached Ruffle HUD compositing

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P1` (`lane/p1-ruffle-hud-cache-and-poll-loop`).

### Scope

Removes uncapped (`--no-vsync`) Windows `WM_PAINT` event-loop stalls in `crates/ow-host/src/app.rs` and caches
Borderlands 2's Scaleform `UI_HUD.HUD` offscreen GPU textures at 60 Hz in `crates/ow-host/src/play/ui_layer.rs` so
intermediate high-framerate frames composite the cached HUD texture directly instead of advancing and re-rasterizing
Ruffle on every rendered frame.

No `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `crates/ow-assets/`, `crates/ow-host/src/{draw,render,gpu,main}.rs`, or `src/` files were
changed. `ParityMode::Reference` is unchanged.

### Root cause

1. **Uncapped event-loop sleep (`app.rs`):** `App::about_to_wait` previously selected `ControlFlow::Wait` /
   `ControlFlow::WaitUntil` even when `--no-vsync` (`!self.options.vsync`) was requested, relying on
   `window.request_redraw()` (low-priority Win32 `WM_PAINT` wakeups) between frames. On Windows, entering
   `MsgWaitForMultipleObjectsEx` with `Wait` / `WaitUntil` introduced multi-millisecond stalls between otherwise
   sub-millisecond presents.
2. **Per-frame Ruffle HUD advance & rasterization (`play/ui_layer.rs`):** `WindowedUiLayer::encode_with_bl2_hud`
   called `player.advance(...)`, `Bl2HudDriver::sync_after_advance(...)`, `player.render_to_texture_view(...)`, and
   `collect_ui_snapshot(...)` on every single rendered frame — even at 500+ Hz — turning `--play` with `UI_HUD.HUD`
   from ~1.6 ms (`--no-ui`) into ~5.7–9.3 ms per frame even though BL2's `UI_HUD.HUD` movie is authored at 30 fps.

### What changed

- **`crates/ow-host/src/app.rs`**:
  - Extracted pure helper `select_control_flow(vsync, backing_off, now, deadline) -> ControlFlow`:
    - Returns `ControlFlow::Poll` when `!vsync && !backing_off` so uncapped runs never sleep waiting on `WM_PAINT`.
    - Preserves `ControlFlow::Wait` / `ControlFlow::WaitUntil(min(retry, deadline))` whenever `vsync || backing_off`
      so VSync-on and minimized/occluded backoff stay low-CPU.
  - Updated `App::about_to_wait` to check `self.past_deadline(event_loop)` before setting `ControlFlow` and calling
    `window.request_redraw()`.
  - Added 2 unit tests (`control_flow_polls_when_uncapped_and_not_backing_off`,
    `control_flow_waits_when_vsync_or_backing_off`).
- **`crates/ow-host/src/play/ui_layer.rs`**:
  - Added `pub const HUD_STEP_INTERVAL_SECS: f32 = 1.0 / 60.0;` (60 Hz cadence, 2x `UI_HUD.HUD`'s 30 fps native rate;
    **UNVERIFIED** host cadence) and `MAX_HUD_ADVANCE_DT_SECS: f32 = 0.25`.
  - Added pure, GPU-free `DiscreteHudKey`, `HudFrameAction`, and `HudCadence` plus `HudTextureCache` inside
    `WindowedUiLayer`:
    - Only throttles when `self.bl2_hud.is_some()` so non-BL2 synthetic `--ui-swf` movies (including
      `--slice-gate --windowed` and deterministic tests) continue stepping and rendering every frame unchanged.
    - Accumulates sanitized `step_dt` (clamped to `0.25 s`) and triggers a full Ruffle advance + `Bl2HudDriver` sync +
      `render_to_texture_view` + `collect_ui_snapshot` whenever the cache is dirty/empty/mismatched, viewport `size`
      changed, accumulated time reaches `HUD_STEP_INTERVAL_SECS`, or a discrete HUD value changed (quantized health /
      shield, ammo in clip / reserve / clip size, weapon family / title / out flag, reloading flag, grenades, level,
      XP bar frame, class mod text, Phaselock active or cooldown on/off transitions, down phase, mission tracker,
      use prompt, hit / second-wind / level-up counters). Smoothly-decaying floats (`crosshair_bloom`, active
      Phaselock / cooldown / bleed-out countdown fractions) animate smoothly at 60 Hz without defeating caching.
    - On cache-reuse frames (`HudFrameAction::ReuseCache`), skips `player.advance`, `sync_after_advance`,
      `render_to_texture_view`, and `collect_ui_snapshot`, directly compositing the cached `wgpu::TextureView`s via
      `compositor.encode_many(...)` and returning the cached `UiSnapshot`.
    - Invalidates and drops cached `wgpu::TextureView`s BEFORE `player.resize_all(...)`, on `attach`, on `queue_movie`,
      on `player_mut`, and on zero-sized or empty states so stale texture views are never retained.
  - Added 4 unit tests (`hud_cadence_renders_first_frame_and_reuses_cache_until_60hz_interval`,
    `hud_cadence_rerenders_immediately_on_discrete_hud_changes`,
    `hud_cadence_invalidates_on_resize_and_clamps_stall_dt`,
    `hud_cadence_never_throttles_non_bl2_movies`).

### Verification

- **Automated tests & static gates:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `cargo test -p ow-host --locked -j 8`: `432 passed; 0 failed; 46 ignored` (0 compiler warnings), including all 6
    new unit tests (`2` in `app::tests`, `4` in `play::ui_layer::tests`).
  - `cargo build --release -p ow-host --locked -j 8`: exited `0` (0 compiler warnings).
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Windowed GPU runtime validation (NVIDIA GeForce RTX 5070 Ti, Vulkan, under `tools/ue_lock.ps1`, `0` `wgpu` validation errors):**
  - `cargo run --release -p ow-host --locked -- --slice-gate --windowed --game "C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"`:
    exited `0`, `14/14 ok` (`notyet 0, error 0`), `X = 14.000/14 = 100.0%`, `1,073` frames presented (`0` skipped),
    `1,880` draw calls, `ui_wgpu=true`, `672` Ruffle `wgpu` UI compositor frames.
  - Release `--map Sanctuary --play --no-world --no-vsync` (2 s scripted wait, `1280x720`):
    - `--no-ui`: `518` frames presented (`0` skipped), median `1.555 ms`, min `1.219 ms`, p95 `12.376 ms`.
    - With real BL2 `UI_HUD.HUD` (5 movies, 60 Hz cached): `475` frames presented (`0` skipped), median `1.572 ms`,
      min `1.175 ms`, p95 `13.382 ms` (`+0.017 ms` median overhead vs `--no-ui`, `0` `wgpu` validation errors).
- **Real-game parity:** Not run (`UNVERIFIED` in the running game; host event-loop polling and 60 Hz Scaleform HUD
  compositing cadence are host performance policies).

### UNVERIFIED items

- `HUD_STEP_INTERVAL_SECS` (`1.0 / 60.0` s) and `MAX_HUD_ADVANCE_DT_SECS` (`0.25` s) are host-side cadence and stall
  guard constants (**UNVERIFIED** against the running game's native Scaleform GFx tick scheduling).
- Interactive live visual verification of smooth 60 Hz crosshair bloom decay and Phaselock countdown bar animation
  under uncapped `--no-vsync` gameplay remains **UNVERIFIED** on this lane (only scripted GPU benchmark and automated
  unit/slice-gate runs were executed).
