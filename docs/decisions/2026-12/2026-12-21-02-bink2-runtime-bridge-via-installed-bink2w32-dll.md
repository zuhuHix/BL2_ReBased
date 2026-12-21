## 2026-12-21: Bink 2 runtime bridge via installed `bink2w32.dll`

AI-assisted (Antigravity / Gemini 4 Neon)

## Context

Borderlands 2 ships two Bink generations inside `WillowGame/Movies/`:
- Bink 1 (`BIK*`, e.g. `2K_logo.bik`, `Gearbox_logo.bik`, `NVidia.bik`, `Loading.bik`, `Attract.bik`, `MegaIntro.bik`,
  and `Ep10_AngelEvent.bik`), which `crates/ow-host/src/bink_video.rs` decodes via the player's external `ffmpeg`
  subprocess (maintainer approval 2026-12-20).
- Bink 2 (`KB2*`, including live-action Voice of God `VO_*_echo_Angel.bik` holograms with alpha planes and Ultra HD
  4K movies such as `Loading_4K.bik` and `Attract_4K.bik`), which external `ffmpeg` cannot decode.

Because `ow-host` is a 64-bit binary and Borderlands 2 ships a 32-bit x86 `Binaries/Win32/bink2w32.dll`, `ow-host`
cannot load `bink2w32.dll` in-process. On 2026-12-21 the maintainer explicitly approved a clean-room standalone 32-bit
local helper crate that dynamically loads the player's own installed `bink2w32.dll` at runtime with automatic graceful
fallback when absent.

## Decision

1. **Standalone zero-dependency 32-bit helper (`tools/bink2_bridge/`):**
   - Add `tools/bink2_bridge/Cargo.toml` and `tools/bink2_bridge/src/main.rs` as a standalone package (`[workspace]`,
     empty `[dependencies]`) intentionally excluded from the root workspace `Cargo.toml` so 64-bit Windows/Linux CI
     builds never require `i686-pc-windows-msvc` and workspace `Cargo.toml` / `Cargo.lock` remain untouched.
   - Compile the runtime loader only under `#[cfg(all(windows, target_arch = "x86"))]` (with a clean non-x86 stub so
     `cargo check` succeeds on 64-bit targets).
   - Dynamically load the player's installed `<BL2>/Binaries/Win32/bink2w32.dll` passed via `--dll <path>` using raw
     `kernel32.dll` FFI (`LoadLibraryW`, `GetProcAddress`, `FreeLibrary`) and resolve the 32-bit stdcall Bink exports
     (`_BinkOpen@8`, `_BinkClose@4`, `_BinkDoFrame@4`, `_BinkCopyToBuffer@28`, `_BinkNextFrame@4`, `_BinkGetError@0`,
     `_BinkGoto@12`, plus optional `_BinkSetSoundTrack@8` and `_BinkSetWillLoop@8`). Zero RAD/Gearbox headers,
     libraries, binaries, or game data enter the repository.
   - Disable audio tracks (`_BinkSetSoundTrack@8(0, null)` with `BINKSNDTRACK`) before opening so the helper never
     touches OS audio devices.
   - Enforce a hard `1..=4096` width/height dimension cap and `checked_mul` before allocating the RGBA8 frame buffer.
   - Stream a 28-byte little-endian `OWB2` wire header (`b"OWB2"`, version `1`, `width`, `height`, `frame_count`,
     `fps_num`, `fps_den`) followed by raw `width * height * 4` RGBA8 frames over raw Win32 stdout (`GetStdHandle` +
     `WriteFile`, bypassing CRT newline translation), exiting cleanly on EOF, `--max-frames`, or broken pipe while
     always calling `_BinkClose@4` and `FreeLibrary` via RAII `Drop` guards.

2. **Seamless Bink 2 bridge integration in `crates/ow-host/src/bink_video.rs`:**
   - Add `BINK2_BRIDGE_ENV_VAR` (`OPENWILLOW_BINK2_BRIDGE`, where `"none"` / `"0"` / `"off"` disables bridging) and
     `WINE_ENV_VAR` (`OPENWILLOW_WINE`).
   - Add strict `parse_bink2_header` / `read_bink2_header` / `parse_owb2_stream_header` validating `1..=4096`
     dimensions, `checked_mul` RGBA byte size, `frame_count >= 1`, and finite FPS clamped to `[1.0, 120.0]`.
   - Add `resolve_bink2_bridge_exe` (`OPENWILLOW_BINK2_BRIDGE`, sibling of `current_exe()`,
     `local/bin/ow-bink2-bridge.exe`, and `tools/bink2_bridge/target/i686-pc-windows-msvc/release/ow-bink2-bridge.exe`)
     and `resolve_installed_bink2_dll(movie_path)` (walking up from `movie_path` via case-insensitive
     `ow_core::install::resolve`, never searching unrelated directories).
   - Extend `BinkVideoPlayer::open` (aliased as `BinkStream`) so `KB2*` files spawn `ow-bink2-bridge.exe` (with
     `CREATE_NO_WINDOW` on Windows, or via `wine` on non-Windows), validate the 28-byte `OWB2` header, and feed raw
     RGBA8 frames into the existing bounded `MAX_RING_FRAMES` ring buffer with strict per-handle `Child::kill` +
     `Child::wait` cleanup (`AGENTS.md` rule 10). When the bridge, DLL, or `wine` (on non-Windows) is absent or
     disabled, return `BinkOpenError::UnsupportedBink2` cleanly so callers such as `AngelVogState` fall back to cooked
     `Tex_StaticAngelMonitor` without errors.

3. **Provenance (`THIRD_PARTY.md`):**
   - Document runtime dynamic loading of the player's own installed `bink2w32.dll` with zero bundled RAD binaries or
     headers.

## Verified vs `UNVERIFIED`

- **Empirically verified against the local Borderlands 2 installation (`Binaries/Win32/bink2w32.dll`):**
  - `BinkHandle` leading field offsets (`width`, `height`, `frames`, `frame_num`, `last_frame_num`, `frame_rate`,
    `frame_rate_div`, `read_error`, `open_flags`) match the container headers of `VO_Ep12_Pt1_02_echo_Angel.bik`
    (`960x540`, `187` frames, `30000/1001` fps, `BINKALPHA`), `Loading_4K.bik` (`3840x2160`, `71` frames,
    `30000/1001` fps, opaque), and `Attract_4K.bik` (`3840x2160`, `5459` frames, `30000/1001` fps, 1 audio track).
  - `BinkCopyToBuffer` pixel-format constants `BINKSURFACE32R = 4` (opaque RGBA8) and `BINKSURFACE32RA = 6`
    (RGBA8 with alpha plane) combined with `BINKCOPYALL` produce exact non-swapped RGBA8 output, visually confirmed on
    decoded proof PNGs (`VO_Ep12_Pt1_02_echo_Angel.bik` blue hologram with real alpha silhouette, `Loading_4K.bik`
    gold Vault title, and `Attract_4K.bik` warm red/yellow billboard and skin tones).
  - `--loop` boundary wrap (frame 187 -> 1), one-shot EOF, and broken-pipe exit (`rc = 0`, clean `_BinkClose@4` +
    `FreeLibrary` teardown) verified against `VO_Ep12_Pt1_02_echo_Angel.bik`.
  - Synthetic wire-protocol, bounds, discovery, fallback, and subprocess lifecycle tests in
    `crates/ow-host/tests/bink2_bridge_e2e.rs` plus the `#[ignore]`d real-install E2E test pass.
- **`UNVERIFIED`:**
  - Non-Windows execution of `ow-bink2-bridge.exe` via `wine` (not tested on Linux in this Windows lane).
  - Live `Borderlands2.exe` in-game audio/video synchronization timing for Bink 2 movies with embedded audio tracks
    (this bridge decodes video only; Angel VoG audio is driven separately through Wwise).
