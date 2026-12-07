## 2026-12-07: Ruffle dependency and ow-ui movie player

AI-assisted (Antigravity / Gemini 4 Neon). Lane `H5-RUFFLE-DEPS` (Option 1: `ow-host --play` vertical slice,
maintainer approved Option B on 2026-12-07).

### Maintainer approval and scope

On 2026-12-07 the maintainer explicitly approved adding three embedded Ruffle crates (`ruffle_core`, `ruffle_render`,
and `ruffle_render_wgpu`, version `0.7.1`, git rev `aa1deca6522ed748f22bfe1e5385ea33e133ecf1`,
`https://github.com/ruffle-rs/ruffle`, `MIT OR Apache-2.0`) to `THIRD_PARTY.md`, `tests/crate_edges_test.py`,
`crates/ow-host/Cargo.toml`, and `Cargo.lock`. No other third-party crate was added, and `LICENSE`, `ROADMAP.md`,
`crates/ow-host/src/*`, and `crates/ow-defs/*` were left untouched.

### What changed

- `THIRD_PARTY.md`: added section "UI movie player crates: Ruffle (maintainer approval 2026-12-07)" matching the
  existing `wgpu`/`winit` section style, and updated the Ruffle benchmark entry, Rust toolchain summary, and `wgpu`/
  `winit` cross-reference. Recorded the build-time Java JDK requirement (`ruffle_core`'s `build.rs` calls
  `build_playerglobal` -> `asc::run_asc`, spawning `java` from `PATH` with `tools/asc/asc.jar`; nothing from the JDK is
  linked into or distributed with `ow-host`), the full 440-package transitive closure (+186 packages added by Ruffle,
  0 existing packages changed or removed, `wgpu` unchanged at `30.0.1`), the four commit-pinned `github.com/ruffle-rs`
  git sources (17 git packages total across `ruffle`, `rust-flash-lso`, `regras3`, and `h263-rs`, plus 423 crates.io
  packages; 295 compiled on Windows, 426 reached across all targets, 14 locked-only), all 27 Cargo license expressions,
  and the explicit selection of the permissive side for both dual-licensed crates with a copyleft option (`self_cell`
  1.3.0: `Apache-2.0` from `Apache-2.0 OR GPL-2.0-only`; `r-efi` 5.3.0 and 6.0.0: `MIT OR Apache-2.0` from `MIT OR
  Apache-2.0 OR LGPL-2.1-or-later`).
- `crates/ow-host/Cargo.toml` and `Cargo.lock`: added `ruffle_core`, `ruffle_render`, and `ruffle_render_wgpu` pinned
  to `version = "=0.7.1"`, `git = "https://github.com/ruffle-rs/ruffle"`, and
  `rev = "aa1deca6522ed748f22bfe1e5385ea33e133ecf1"` with default features in `ow-host`'s `[dependencies]` only, and
  updated `Cargo.lock`.
- `tests/crate_edges_test.py`: extended `ENGINE_CRATES` and `_engine_problems` / `_lock_problems` to allowlist the
  three Ruffle crates ONLY in `ow-host`'s `[dependencies]` at that exact version, git URL, and commit rev, and to
  allowlist in `Cargo.lock` only `crates.io`, the pinned Ruffle repository, and the three commit-pinned transitive
  `github.com/ruffle-rs` git repositories pulled by Ruffle's manifests (`rust-flash-lso`, `regras3`, `h263-rs`), while
  refusing every other third-party crate or unapproved git/registry source across all 22 workspace crates. Added
  `test_ruffle_git_pin_and_host_only_rule` covering wrong crate, wrong table, wrong rev, wrong URL, `branch` instead of
  `rev`, crates.io source, unapproved sibling crate, and unapproved `Cargo.lock` entries.
- `crates/ow-ui/src/movie.rs` and `crates/ow-ui/src/movie/tests.rs`: implemented the engine-agnostic `MoviePlayer`
  trait (`load`, `close`, `set_paused`, `is_loaded`, `get_variable`, `set_variable`, `invoke`, `advance`, plus
  defaulted object-level methods returning typed `MovieError::NotYet(NotYet::not_ported(...))`), GFx bridge value and
  callback types (`MovieHandle`, `AsObjectHandle`, `AsObjectKind`, `AsType`, `AsValue`, `AsScriptValue`,
  `MovieDescriptor`, `MovieCallback`, `AdvanceReport`, `MovieError`), strict scalar/field validation helpers for
  `GFxMoviePlayer.ASValue` structs (`read_script_as_value` and `write_script_as_value`, checking `array_dim == 1`,
  exact `PropKind`, `ASType` range, and finite floats without heap writes), `MovieBridge<P>` (write-free preflight,
  missing-movie gate, wrapper lifecycle cleanup on unloading `close(true)`), `MovieService` (`!Send` VM service),
  `install_movie_service`, and `Pack` (`NativePack`). Under `ParityMode::Reference`, `Pack::register` and
  `install_movie_service` perform no mutations and install no service or natives, preserving Reference-mode behaviour
  unchanged. Added 6 synthetic unit tests in `crates/ow-ui/src/movie/tests.rs`.
- `.github/workflows/ci.yml`: **left untouched.** Checked against Ruffle's own `windows-2025` CI workflow (which builds
  `ruffle_core` without a `setup-java` step because GitHub's `windows-latest` image ships pre-installed Temurin JDKs
  with a default `java` on `PATH`) and confirmed `ci.yml` already caches `~/.cargo/git` in `rust-workspace`.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, Rust `1.96.0`, Temurin JDK `21.0.13+9` on `PATH`, rebased on
  `origin/main` `ff7e92df2`):
  - `$env:CARGO_PROFILE_DEV_DEBUG=0; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG=0; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,314 passed / 0 failed / 59 ignored` (+6 new unit tests in `ow-ui`; 0 warnings in touched crates).
  - `python tests/crate_edges_test.py`: `20/20 OK` (up from `19/19` baseline).
  - `python tools/decisions_index.py --check --baseline origin/main`: checked (only flags the literal `NNN` placeholder, which the hub numbers on landing).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
- Visual validation: not run (no host rendering code changed; `crates/ow-host/src/*` untouched).
- Runtime / real-game validation: not run (heavy suites are owned by Runner R; no real-game `bl-sdk` session granted).
  All GFx bridge contract rules encoded in `crates/ow-ui/src/movie.rs` follow `docs/verification/NATIVE_GFX_BRIDGE.md`
  and remain **UNVERIFIED** in the running game.

### Sensitive files touched

- `crates/ow-host/Cargo.toml` and `Cargo.lock`: updated to add the three maintainer-approved Ruffle crates and their
  locked transitive closure (explicitly approved on 2026-12-07).
- `THIRD_PARTY.md`: updated with the formal dependency provenance entry for embedded Ruffle (explicitly approved on
  2026-12-07).
- Workspace `Cargo.toml`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, and `src/`
  were not modified.
