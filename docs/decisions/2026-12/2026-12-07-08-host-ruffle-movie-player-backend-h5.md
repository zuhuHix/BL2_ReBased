## 2026-12-07: Host Ruffle movie player backend and UI compositor (H5-RUFFLE-HOST)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `H5-RUFFLE-HOST` (Option 1: `ow-host --play` vertical slice,
stacked on `feature/host-ruffle-deps`).

### Scope

Implements the concrete Ruffle 0.7.1 `ow_ui::movie::MoviePlayer` backend and fullscreen premultiplied-alpha
WGSL UI compositor in `ow-host`, using the pinned `ruffle_core`, `ruffle_render`, and `ruffle_render_wgpu`
dependencies already landed on `feature/host-ruffle-deps`. No new crate was added, and `THIRD_PARTY.md`,
`Cargo.toml`, `Cargo.lock`, `LICENSE`, `crates/ow-ui/*`, and all other `ow-host` modules were left untouched.

### What changed

- `crates/ow-host/src/ui.rs`:
  - `normalize_swf_bytes` (`SwfContainerKind`, `NormalizedSwf`): validates raw movie payloads write-free,
    accepting standard `FWS`/`CWS` SWF bytes and normalizing BL2 Scaleform `GFX`/`CFX` container headers in
    memory to `FWS`/`CWS`, rejecting truncated, version-0, unsupported (`ZWS`, unknown signature), corrupt
    zlib, or malformed tag streams cleanly with `MovieError::Backend`. For AVM1 movies, injects a small
    frame-1 `DoAction` bridge (pure Adobe SWF v9 bytecode; no game bytes) that registers `__ow_bridge` via
    `flash.external.ExternalInterface.addCallback` and installs the three `_global` Scaleform hooks
    (`CLIK_loadCallback`, `CLIK_unloadCallback`, `gfxProcessSound`, per `docs/verification/NATIVE_GFX_BRIDGE.md`).
    Before `"get"` or `"invoke"` results cross Ruffle's `ExternalInterface` (`Value::from_avm1`), a
    `DefineFunction2` sanitizer inside the AVM1 bridge maps `"movieclip"` and `"function"` values to
    `undefined` (`NATIVE_GFX_BRIDGE.md:223,233`) and clones `Array` / plain `Object` values into fresh
    acyclic copies bounded by `MAX_VALUE_DEPTH = 32`, an ancestor `seen` stack (`===`), and a total visited
    node cap (`MAX_SANITIZE_NODES = 1024`), breaking cycles or excess nesting cleanly to `undefined` so
    cyclic AS2/CLIK graphs cannot stack-overflow inside Ruffle.
  - `RuffleMoviePlayer` implementing `ow_ui::movie::MoviePlayer`:
    - Dual render modes: `new_headless` / `new_headless_with_size` using `ruffle_render::backend::null::NullRenderer`
      (for unit tests and headless `--play-script` runs with no GPU device) and `new_wgpu` sharing `ow-host`'s
      existing `wgpu::Instance`, `wgpu::Adapter`, `wgpu::Device`, and `wgpu::Queue` through
      `ruffle_render_wgpu::descriptors::Descriptors` and a lightweight `GpuTextureTarget` (`Rgba8Unorm`,
      `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC`, no per-frame CPU readback).
    - Supports multiple concurrent `MovieHandle` instances stored in a deterministic `BTreeMap`, deterministic
      frame stepping bounded by `MAX_FRAMES_PER_ADVANCE = 8` (no wall-clock drift), `load`, `close`,
      `set_paused`, `is_loaded`, `get_variable`, `set_variable`, `invoke`, `advance`, `drain_callbacks`,
      `resize`, `resize_all`, `render_to_texture`, and `render_to_texture_view`.
    - Enforces write-free preflight on descriptors, dotted paths (`MAX_PATH_SEGMENTS = 64`), finite floats,
      value recursion depth (`MAX_VALUE_DEPTH = 32`), non-negative finite `delta_seconds`, and viewport sizes.
      `AsValue::Object` handle marshalling and defaulted object-level `MoviePlayer` methods remain typed
      `MovieError::NotYet(NotYet::not_ported(..., GFX_BRIDGE_RECORD))`.
    - Captures synchronous `ExternalInterface.call`, `fscommand`, `_global.CLIK_loadCallback`,
      `_global.CLIK_unloadCallback`, and `_global.gfxProcessSound` callbacks into `AdvanceReport`.
  - `UiCompositor`: fullscreen triangle WGSL compositor (`LoadOp::Load`, no depth attachment,
    `PREMULTIPLIED_ALPHA_BLENDING`) with automatic sRGB-to-linear conversion for sRGB scene targets and direct
    blending for non-sRGB targets, exposing `create_bind_group`, `encode_bind_group`, `encode`, and
    `encode_many` for Wave-2 `PlayDrawer` integration.
- `crates/ow-host/src/lib.rs`: added `pub mod ui;` right after `pub mod stats;`.
- `crates/ow-host/src/ui/tests.rs`: added 8 headless synthetic SWF unit tests plus 1 `#[ignore]` offscreen
  shared-device wgpu + `UiCompositor` test (all fixtures assembled in memory from the public SWF spec; zero
  game bytes), covering lifecycle/pause/close, variable round-trips and strict preflight, ActionScript method
  invocation (`this` binding, `ExternalInterface`, `fscommand`, CLIK/sound hooks), `CFX`/`GFX` normalization
  and malformed-payload refusal, concurrent movie isolation and deterministic stepping, cyclic object/array/deep-chain
  sanitization without crashing, `MovieClip` -> `AsValue::Undefined` mapping (while clip properties stay
  accessible), and `ow_ui::movie::MovieBridge` / `ParityMode::Reference` invariance.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, Rust `1.96.0`, Temurin JDK `21.0.13+9` on `PATH`, rebased
  on `origin/main` `21fb48ef8`):
  - `$env:CARGO_PROFILE_DEV_DEBUG=0; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG=0; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,339 passed / 0 failed / 60 ignored` across 48 test binaries (+8 headless synthetic SWF unit tests and +1 `#[ignore]` offscreen wgpu test in `ow-host`; 0 warnings in touched crates).
  - `$env:CARGO_PROFILE_DEV_DEBUG=0; cargo test -p ow-host --locked -j 8 -- --ignored ui::tests`: `1 passed / 0 failed` (`wgpu_shared_device_renders_movie_and_compositor_blits_over_scene`, 0 wgpu validation errors).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
- Visual validation: not run (no window or installed-game scene run; heavy suites are owned by Runner R).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every GFx / Scaleform
  bridge rule encoded in `crates/ow-host/src/ui.rs` (path resolution, value conversion, `CFX`/`GFX` header
  normalization, `_global` hooks, and pause/close semantics) remains **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`,
`crates/ow-package/`, and `src/` were not modified).
