## 2026-12-08: Remote desktop cursor mouselook fallback, right-click drag look, and arrow-key turn backup

AI-assisted (Antigravity / Gemini 4 Neon). Lane `lane/fix-remote-desktop-mouselook`.

### Scope

Fixes frozen mouselook in `ow-host` over Remote Desktop / Virtual Desktop streaming environments (RDP, Quest Virtual
Desktop, Parsec, Sunshine/Moonlight) where Windows injects absolute `WM_MOUSEMOVE` (`WindowEvent::CursorMoved`) events
without raw `DeviceEvent::MouseMotion` deltas. No third-party crate, dependency, or sensitive core file was changed.

### What changed

- **`crates/ow-host/src/app.rs`**:
  - Added pure, unit-testable `CursorFallback` state machine tracking `last_raw_motion`, `last_cursor`, and
    `pending_recenter`:
    - `note_raw_motion(now)` records raw `DeviceEvent::MouseMotion` timestamps and clears cursor history so local
      physical mice using Windows Raw Input stay unchanged and never double-count within the `100 ms` suppression
      window.
    - `reset()` clears cursor history and pending recenter targets on grab transitions, focus loss, resize, and
      right-click drag transitions so re-grabbing never snaps the view.
    - `on_cursor_moved(now, pos, window_size, grabbed)` computes bounded relative deltas (rejecting non-finite
      positions, zero deltas, and stale jumps `> 500 px`), ignores synthetic warp-back events within `2 px` of the
      recenter target, and requests physical-pixel recentering to window center only when crossing outside the central
      50% box (`|x - cx| > w * 0.25 || |y - cy| > h * 0.25` for windows `>= 64x64`). If a remote desktop ignores
      `set_cursor_position`, subsequent non-center moves continue emitting exact deltas without snapping.
  - Wired `CursorFallback` into `App::device_event`, `App::sync_grab`, and `App::window_event`, forwarding fallback
    deltas to both `Drawer::mouse_motion` and `InputCollector::mouse_motion`, and calling `InputCollector::take_with_dt`
    from `App::frame`.
- **`crates/ow-host/src/play.rs`**:
  - Added held arrow-key tracking (`arrow_left`, `arrow_right`, `arrow_up`, `arrow_down`) and `KEY_TURN_PER_SECOND`
    (`20_000` rotator units/s, ~110 deg/s, ~333 units per 60 Hz tick; host fallback, `UNVERIFIED` in game) in
    `InputCollector::take_with_dt` (with `take()` delegating at nominal `step_seconds()` and frame-time stalls clamped
    at `0.1 s`), while keeping initial-press `ui_nav` and `ui_tab_toggle` latching intact for vendor menu navigation.
  - Added `InputCollector::right_button` / `is_drag_looking` handling `MouseButton::Right` so holding Right Mouse
    Button while ungrabbed (`!self.look`) temporarily enables drag-look without needing cursor confinement, preserved
    across per-frame `set_look(false)` sync calls and cleared on button release, regular grab acquisition, or focus
    loss.
- **Unit tests (`crates/ow-host/src/app.rs`, `crates/ow-host/src/play/tests.rs`)**:
  - Added 5 `CursorFallback` unit tests covering delta emission without raw motion, 100 ms raw-motion suppression,
    central-50% recentering and synthetic warp-back suppression, ignored `set_cursor_position` resilience, and
    `reset()` anti-snap behavior.
  - Added 2 `InputCollector` unit tests covering held arrow-key turn with vendor UI press preservation and right-click
    drag-look lifecycle.

### Verification

- **Crate-edge and static rule checks (`python tests/crate_edges_test.py`)**: `21/21 OK` (N2/N3/N6/N7/R3 and
  dependency closure clean).
- **Host unit tests (`cargo test -p ow-host --locked -j 8`, debug info off)**: `404 passed / 0 failed / 42 ignored`
  (0 compiler warnings), including all 7 new tests (`5` in `app::tests`, `2` in `play::tests`).
- **Leak gate (`python tools/leak_gate.py --strict --range origin/main..HEAD`)**: 0 errors, 0 warnings.
- **Decision index check (`python tools/decisions_index.py --check --baseline origin/main --at HEAD`)**: OK.

### UNVERIFIED items

- Interactive mouselook feel, recenter behavior, right-click drag look, and keyboard arrow-key turning over live
  Remote Desktop / Virtual Desktop sessions (RDP, Quest Virtual Desktop, Parsec, Sunshine/Moonlight) and on a physical
  local mouse remain **UNVERIFIED** on this lane (only synthetic unit tests and static checks were executed here).
- `KEY_TURN_PER_SECOND` (`20_000` rotator units/s) is a host fallback choice (`UNVERIFIED` against Borderlands 2's
  in-game controller/keyboard turn rate).
