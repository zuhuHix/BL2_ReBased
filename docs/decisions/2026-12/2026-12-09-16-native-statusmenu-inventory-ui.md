## 2026-12-09: Native StatusMenu Scaleform driver, ECHO Inventory overlay, and lazy play-loop wiring

AI-assisted (Antigravity / Gemini 4 Neon). Lane `INV3` (`lane/inv3-inventory-scaleform-and-overlay`).

### Scope

Wires the live playable Inventory UI into `ow-host --play` on top of PR #1056 (`ow_assets::swf_movie::convert_status_menu_bundle` -> `StatusMenuSwfBundle`) and PR #1057 (`crates/ow-host/src/inventory.rs` + `Snapshot::inventory_ui: Option<InventoryOverlayView>`), combining Borderlands 2's native Scaleform `UI_StatusMenu.StatusMenu` chrome over embedded Ruffle 0.7.1 with a crisp, readable ECHO Inventory overlay (`overlay.rs`) and zero gameplay FPS overhead while closed.

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-assets/`, `src/`, `crates/ow-host/src/app.rs`, or any existing decision file.

### What Changed

1. **Native BL2 Scaleform `UI_StatusMenu.StatusMenu` driver (`crates/ow-host/src/inventory_movie.rs`, `crates/ow-host/src/lib.rs`):**
   - Added `Bl2InventoryDriver` driving `UI_StatusMenu.StatusMenu` loaded directly at `_root` via `RuffleMoviePlayer::load_with_virtual_assets`, using clean-room clip/method paths from `docs/verification/INVENTORY_MOVIE_PROTOTYPE.md`, `tools/hud_overlay/inventory.js`, and `tools/hud_overlay/item_card.js`.
   - Implements two presentation modes (`StatusMenuPresentation`):
     - `EchoChromeWithOverlay` (default for `--play`): boots `_root` onto `"inventory"`, jumps `ring` to its final open frame (`_totalframes`, e.g., frame 35/35) so the curved translucent ECHO glass (`_alpha = 32`) and `scanlines` (`_alpha = 9`) span the full viewport immediately, highlights `header.nav3` (`INVENTORY`), and hides `inventory._visible = false`, `tooltips._visible = false`, and conflicting interior placeholder sub-clips so internal `inventory` tweens never bleed placeholder `AMMO 9999/999` or `STORAGE 1520` behind `overlay.rs` (`UNVERIFIED` host presentation choice).
     - `NativeFullPanels`: diff-pushes slots (`equippedPanel.cell1..cell8`), backpack sort/capacity, ammo pools, currency digits, and `mainCard`/`compareCard` (`SetTitle`, `SetTopStat`, `SetFunStats`, `SetLevelRequirement`, `SetValue`, `TweenCards`) for diagnostics and probing.
   - Includes pure clean-room helpers (`ammo_clip_and_frame`, `linear_rgb_to_hex_u32`, `item_mark_code`, `compare_arrow_label`, `escape_flash_html`) and `AppliedInventoryCache` diff-skipping (zero redundant AVM1 calls on unchanged views).

2. **ECHO Inventory overlay & expanded GPU rect budget (`crates/ow-host/src/overlay.rs`):**
   - Raised `GPU_MAX_RECTS` from `24_576` to `65_536` so full 4-column side-by-side Compare screens (8 equipped slots + backpack rows + two detailed stat cards + ammo + currency + keybinds) never truncate glyphs.
   - Extended `glyph_5x7` with `*`, `=`, `^`, and `?`.
   - Added `rects_inventory_overlay(width, height, view, native_statusmenu_active)`:
     - Works standalone (dark ECHO scrim + top `[1 MISSIONS]..[5 CHALLENGES]` bar + `MAYA LV` badge) when `StatusMenu.swf` is unavailable, and layers cleanly inside native `StatusMenu.swf` (translucent panels + compact top-left `MAYA LV` badge clear of the native Scaleform `header`) when booted.
     - Renders Equipped (4 numbered weapon slots + 2x2 gear grid), Backpack (category sub-headers, rarity color stripes, `*FAV` / `JUNK` badges, scroll indicators, prices), Selected Item Card, side-by-side Equipped Compare Card (green up / red down triangle deltas), Pending Swap banner, feedback toast, 7-pool Ammo + `$` / Eridium footer, and context-sensitive PC keybind strip (`UNVERIFIED` host presentation layout).

3. **Zero gameplay FPS overhead when closed (`crates/ow-host/src/play/ui_layer.rs`, `crates/ow-host/src/main.rs`):**
   - Best-effort converts `StatusMenuSwfBundle` via `convert_status_menu_bundle_with_loc` in `main.rs`, logging `inventory ui: loaded native BL2 UI_StatusMenu.StatusMenu (... movies, ... virtual SWF assets, ... KiB in ... ms)` and falling back gracefully to standalone overlay when unavailable.
   - `WindowedUiLayer` keeps `StatusMenu.swf` unloaded (dormant) until the first frame where `inventory_ui.is_some()`, then loads and pre-warms it lazily (`INVENTORY_PREWARM_FRAMES`).
   - Whenever `inventory_ui.is_none()`, `WindowedUiLayer::encode_with_bl2_ui` never advances, syncs, or composites the `StatusMenu` movie handle, preserving full gameplay FPS and the 60 Hz `HudCadence` cache.
   - Whenever `inventory_ui.is_some()`, `bl2_hud` is suppressed so gameplay HUD elements do not bleed behind the ECHO menu, `StatusMenu` steps under discrete dirty-key + 60 Hz cadence gating (`DiscreteInventoryKey`), and `hud_cache` invalidates cleanly on open, close, and state changes.

4. **Cursor grab release/restore & `--play-script` directives (`crates/ow-host/src/play.rs`, `crates/ow-host/src/play/script.rs`, `crates/ow-host/src/play/tests.rs`):**
   - Shared `modal_open: Arc<AtomicBool>` through `ActionBridge` (`wants_cursor_released` / `wants_grab`) so opening Inventory (or Vendor) releases cursor grab cleanly and closing restores normal mouselook without editing `app.rs`.
   - Wired `Snapshot::inventory_ui` into `PlayDrawer::encode` and `PlayDrawer::shoot` (screenshots).
   - Added `--play-script` directives (`inventory`, `inv_compare`, `inv_up`, `inv_down`, `inv_left`, `inv_right`, `inv_sort`, `inv_equip`) for deterministic automated runs and screenshot captures while leaving `--walk` and `--slice-gate` unchanged.

### Verification and status

All Scaleform presentation rules (`ring` final-frame jump, `ring._alpha = 32`, `scanlines._alpha = 9`, `inventory._visible = false` chrome layering, `overlay.rs` panel geometry, and lazy boot cadence) are clean-room host approximations and remain **UNVERIFIED** against the running game (`AGENTS.md` rule 7; no live `bl-sdk` session was run on this lane).

- **Automated workspace shape check (`python tests/crate_edges_test.py`):** `21 passed; 0 failed` (`OK`).
- **Automated unit tests (`cargo test -p ow-host --locked -j 8`, Windows, JDK 21, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`):** `479 passed; 0 failed; 61 ignored` (`0` warnings), plus `cargo build -p ow-host --locked -j 8` (`0` warnings). New tests cover `inventory_movie::tests` (3 synthetic tests + 1 ignored real-install GPU proof), `overlay::tests::rects_inventory_overlay_renders_normal_and_compare_views_within_gpu_budget`, `play::ui_layer::tests::hud_cadence_invalidates_on_inventory_open_close_and_state_changes`, `play::tests::inventory_open_releases_cursor_grab_and_close_restores_smooth_play`, and `play::tests::play_script_inventory_directives_drive_inventory_and_compare_deterministically`.
- **Automated real-install GPU proof & visual inspection (`cargo test -p ow-host --locked -j 8 --lib inventory_movie::tests::real_bl2_statusmenu_renders_normal_and_compare_views_on_wgpu -- --ignored --nocapture`, `OW_BL2_ROOT="C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"`):** `1 passed; 0 failed`, `0` wgpu validation errors. Verified lazy dormancy before open (`movie_count == 1`), lazy boot on first open (`movie_count == 2`), closed-frame zero stepping after close, and visually inspected all four 1280x720 offscreen PNGs (native chrome only, combined normal inventory, combined side-by-side compare with green/red arrows and swap banner, and standalone fallback). Initial visual inspection caught two defects — `ring` paused mid-wipe at frame 10/35 and internal `inventory` timeline/tweens re-exposing placeholder `AMMO 9999/999` and `STORAGE 1520` — both fixed (`ring.gotoAndStop(_totalframes)` and `inventory._visible = false`) and re-verified clean on fresh PNGs with zero double-text or placeholder bleed-through.
- **Leak and decision checks:** `python tools/decisions_index.py --check --baseline origin/main --at HEAD` (`OK`) and `python tools/leak_gate.py --strict --range origin/main..HEAD` (`0 errors, 0 warnings`) run on the final commit before push.
- **Real-game live parity:** not run (`UNVERIFIED`).

### Sensitive files touched

None.
