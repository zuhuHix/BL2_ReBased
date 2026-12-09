## 2026-12-09: Ignore winit `MOUSE_MOVE_ABSOLUTE` raw mouse motion and tighten coalesced-warp radius

AI-assisted (Antigravity / Gemini 4 Neon). Lane `F5` (`lane/f5-fix-winit-absolute-raw-mouse`).

### Scope

Fixes Virtual Desktop / Remote Desktop / Parsec mouse-look slamming straight down to `-89 deg` in `ow-host` caused by
`winit-0.30.13`'s Windows Raw Input bug (`MOUSE_MOVE_ABSOLUTE` desktop coordinates forwarded as relative
`DeviceEvent::MouseMotion` deltas), and tightens `CursorFallback`'s coalesced-warp detection radius so ignored
`SetCursorPos` calls never misclassify real pointer movement as a synthetic warp-back.

No `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, or `src/` files were changed.

### Root cause

In `winit-0.30.13` (`src/platform_impl/windows/event_loop.rs`), the Windows `WM_INPUT` (`RAWMOUSE`) handler checks
`util::has_flag(mouse.usFlags as u32, MOUSE_MOVE_RELATIVE)`. Because Win32 defines `MOUSE_MOVE_RELATIVE == 0`,
`bitset & 0 == 0` is always true even when `MOUSE_MOVE_ABSOLUTE` (`1`) is set. On Virtual Desktop, RDP, Parsec, and
other absolute-pointer devices, Windows sends `0..=65535` normalized desktop coordinates in `(lLastX, lLastY)` (for
example `(32768.0, 32768.0)`), which `winit-0.30.13` emits verbatim as `DeviceEvent::MouseMotion { delta }`.

Previously, `App::device_event` in `crates/ow-host/src/app.rs` unconditionally passed every non-zero finite
`DeviceEvent::MouseMotion` to `cursor_fallback.note_raw_motion(...)` (suppressing the `CursorMoved` fallback introduced
in `docs/decisions/2026-12/2026-12-08-16-remote-desktop-cursor-mouselook-fallback.md`) and forwarded the huge positive
coordinates straight into `drawer.mouse_motion` and `input.mouse_motion`, pinning camera pitch straight down on every
move.

### What changed

- **`crates/ow-host/src/app.rs`**:
  - Made `CursorFallback<D = DeviceId>` generic over device ID (`D: PartialEq`, defaulting to
    `winit::event::DeviceId`) with a manual `Default` implementation so raw-motion filtering stays pure and
    unit-testable without `winit` internals.
  - Added `CursorFallback::on_raw_motion(&mut self, device: D, now: Instant, delta: (f64, f64)) -> Option<(f64, f64)>`
    and `CursorFallback::take_absolute_raw_log(&mut self) -> bool`:
    - Rejects non-finite and `(0.0, 0.0)` deltas.
    - Tracks `ignored_raw_devices: Vec<D>` (capped at `MAX_IGNORED_RAW_DEVICES = 32`); packets from an already-latched
      device return `None` immediately without touching `last_raw_motion`.
    - Detects the Win32 `MOUSE_MOVE_ABSOLUTE` `0..=65535` signature (`delta.0 >= 0.0 && delta.1 >= 0.0 && (delta.0 >=
      ABSOLUTE_RAW_DETECT_PX || delta.1 >= ABSOLUTE_RAW_DETECT_PX)` with `ABSOLUTE_RAW_DETECT_PX = 1000.0`): latches
      the device (up to cap), clears `last_raw_motion = None` so `CursorMoved` fallback activates immediately on the
      next or same-frame move, and returns `None`.
    - Rejects single-packet raw spikes exceeding `MAX_RAW_MOUSE_DELTA_PX = 400.0` (`delta.0.abs() > 400.0 ||
      delta.1.abs() > 400.0`) without latching the device or arming raw-motion suppression.
    - Accepts genuine relative mouse packets, calls `note_raw_motion(now)` (suppressing `CursorMoved` for `100 ms` so
      physical mice never double-count), and returns `Some(delta)`.
  - Updated `App::device_event` to route `DeviceEvent::MouseMotion { delta }` through
    `self.cursor_fallback.on_raw_motion(id, Instant::now(), delta)`, forwarding only `Some((dx, dy))` to `drawer` and
    `input`, and emitting one stderr diagnostic line (`"input: ignoring absolute raw mouse device (winit
    MOUSE_MOVE_ABSOLUTE); using CursorMoved fallback"`) the first time an absolute-raw device is latched.
  - Tightened `coalesced_warp` in `CursorFallback::on_cursor_moved` to require
    `d_target_sq <= MAX_COALESCED_WARP_RADIUS_PX * MAX_COALESCED_WARP_RADIUS_PX` (`MAX_COALESCED_WARP_RADIUS_PX =
    128.0` px around center) in addition to `d_target_sq < d_prev_sq`, so when a remote desktop ignores `SetCursorPos`
    and the user moves far toward center within `150 ms`, the move is emitted as its real delta rather than an inverted
    warp residual.
  - Added 4 unit tests in `crates/ow-host/src/app.rs`:
    - `absolute_raw_mouse_motion_is_ignored_and_allows_cursor_fallback`
    - `physical_mouse_device_still_works_alongside_ignored_absolute_device`
    - `raw_mouse_spike_above_cap_is_rejected_without_suppressing_fallback`
    - `coalesced_warp_ignores_far_real_move_when_recenter_ignored`

### Verification

- **Crate-edge and static rule checks (`python tests/crate_edges_test.py`)**: `21/21 OK`.
- **Host unit tests (`cargo test -p ow-host --locked -j 8`)**: `418 passed; 0 failed; 44 ignored` (0 compiler
  warnings), including all 4 new `app::tests` cases (`13` total in `app::tests`).
- **Decision index check (`python tools/decisions_index.py --check --baseline origin/main --at HEAD`)**: `OK`.
- **Leak gate (`python tools/leak_gate.py --strict --range origin/main..HEAD`)**: `0 errors, 0 warnings`.

### UNVERIFIED items

- Live interactive mouse-look over Quest Virtual Desktop, RDP, Parsec, Sunshine/Moonlight, and alongside a local
  physical hardware mouse remains **UNVERIFIED** on this lane (only automated unit tests and static gates were run).
- `MAX_RAW_MOUSE_DELTA_PX` (`400.0`), `ABSOLUTE_RAW_DETECT_PX` (`1000.0`), and `MAX_COALESCED_WARP_RADIUS_PX` (`128.0`)
  are host-side input guard thresholds (`UNVERIFIED` against extreme high-DPI polling setups or rare remote-desktop
  coordinate bursts).
