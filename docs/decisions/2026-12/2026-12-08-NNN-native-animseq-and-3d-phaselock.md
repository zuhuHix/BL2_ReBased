## 2026-12-08: Pure-Rust native AnimSequence decoder and 3D procedural Phaselock vortex (Track P2)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P2-ANIMSEQ-AND-3D-PHASELOCK` (Track P Wave 1, on `origin/main` `fbd6d43fa`).

### Scope

Delivers two self-contained upgrades preparing Maya's first-person animation and Phaselock presentation for Wave 2 `--play` wiring (with the 3D Phaselock vortex immediately active in `VfxRenderer`):

1. **Pure-Rust native `.upk` `AnimSequence` / `AnimSet` compressed-track decoder (`crates/ow-assets/src/anim_seq.rs`)**: decodes version 832/46 Borderlands 2 `AnimSet` and `AnimSequence` exports directly from installed `.upk` packages into `ow_assets::animation::AnimSet` / `AnimSequence` / `RawKey` with `#![forbid(unsafe_code)]`, zero third-party crates, and strict bounds checking.
2. **Real 3D procedural mesh + animated WGSL Phaselock vortex (`crates/ow-host/src/vfx.rs`)**: replaces the flat 2D Phaselock billboard quads (`SHAPE_PHASELOCK_ORB` / `SHAPE_PHASELOCK_HALO`) in `VfxRenderer` with a dedicated procedural 3D mesh + animated WGSL shader pipeline (inner UV-sphere energy core, two counter-rotating tilted 3D toroidal tether rings, and outer translucent Fresnel containment bubble) while keeping all existing `VfxRenderer` / `VfxState` / `PhaselockOrb` APIs and quad tracers/muzzle/sparks compatible.

Owned files only:
- `crates/ow-assets/src/anim_seq.rs` (NEW)
- `crates/ow-assets/src/anim_seq/tests.rs` (NEW)
- `crates/ow-assets/src/lib.rs` (`+1` line: `pub mod anim_seq;`)
- `crates/ow-host/src/vfx.rs`
- `crates/ow-host/src/vfx/tests.rs`
- This decision file (`docs/decisions/2026-12/2026-12-08-NNN-native-animseq-and-3d-phaselock.md`)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, `crates/ow-host/src/down*`, `crates/ow-host/src/world*`, `crates/ow-host/src/anim/gpu*`, `crates/ow-host/src/material*`, `crates/ow-host/src/render*`, `crates/ow-host/src/viewmodel*`, or `crates/ow-host/src/play*`.

### What changed

- **Native `.upk` `AnimSequence` / `AnimSet` layout and decoders (`crates/ow-assets/src/anim_seq.rs`)**:
  - Recovered `AnimSequence.AnimationKeyFormat` (`0=AKF_ConstantKeyLerp`, `1=AKF_VariableKeyLerp`, `2=AKF_PerTrackCompression`) and `AnimSequence.AnimationCompressionFormat` (`0=ACF_None`, `1=ACF_Float96NoW`, `2=ACF_Fixed48NoW`, `3=ACF_IntervalFixed32NoW`, `4=ACF_Fixed32NoW`, `5=ACF_Float32NoW`, `6=ACF_Delta40NoW`, `7=ACF_Delta48NoW`, `8=ACF_Identity`, `9=ACF_PolarEncoded32`, `10=ACF_PolarEncoded48`) from `Engine.upk`.
  - Binary tail after tagged properties (property offset 4): `RawAnimationData` count (`i32`, `0` across all 873 inspected cooked exports; raw `PosKeys`/`RotKeys` fallback also supported when `CompressedByteStream` is empty), followed by `CompressedByteStream` byte count (`i32`) and payload ending at the export's exact final byte.
  - Implements clean-room pure-Rust decoders (rule N3 math via `ow_core::num`) for `ACF_None`, `ACF_Float96NoW`, `ACF_Fixed48NoW`, `ACF_IntervalFixed32NoW` (both uniform `[origins, extents]` and per-track interleaved `(origin, extent)` layouts with partial component masks), `ACF_Fixed32NoW`, `ACF_Float32NoW`, `ACF_Identity`, and Gearbox's `ACF_PolarEncoded32` (3 sign bits + 18-bit concentric-ring polar grid with `max_ring = 511` + 11-bit `w = 1 - (b11 / 2047)^2`, angle scale `pi/2 + 0.001`) and `ACF_PolarEncoded48` (`u16` `w = 1 - (b16 / 65535)^2` + `u32` with 3 sign bits + 28-bit concentric-ring polar grid with `max_ring = 16383`, angle scale `pi/2 + 0.001`).
  - Handles `AKF_ConstantKeyLerp` (single-key uncompressed 12-byte fallback, uniform key resampling), `AKF_VariableKeyLerp`, and `AKF_PerTrackCompression` (packed 32-bit header: format bits `31..28`, time-table flag bit `27`, axis mask bits `26..24`, key count bits `23..0`; 4-byte-aligned `u8`/`u16` frame time tables switched at `NumFrames > 255`; 4-byte track end alignment).
  - Enforces exact byte exhaustion (`max_consumed == stream.len()` and `stream_end == obj_end`), finite translations, and unit quaternions, outputting directly into `ow_assets::animation::RawKey` (root rotation direct, non-root rotations conjugated) so `AnimSet::bind` reproduces `BoneTransform` rotations matching `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`.
  - Public API: `decode_anim_sequence`, `load_anim_set`, `load_siren_hands_anim_sets` (loads all 9 Maya first-person hands `AnimSet`s from `GD_Siren_Streaming_SF.upk`, including `Anim_Siren.Siren_1st` with `Phase_Lock_Lift` and all weapon-family hands sets).
- **Procedural 3D Phaselock vortex (`crates/ow-host/src/vfx.rs`)**:
  - `build_phaselock_vortex_mesh` builds a static procedural 3D mesh (`2,250` vertices, `12,240` indices) with 4 layered parts: inner UV-sphere energy core (`r = 0.62`, 24x16), two counter-tilted 3D toroidal energy tether rings (`R = 1.12`/`1.24`, 48x12), and outer translucent containment bubble sphere (`r = 1.48`, 28x18).
  - `evaluate_phaselock_anim` computes deterministic cast scale-in (ease-out cubic with subtle settle), sustained harmonic breathing pulse on `sim_time`, and end-of-duration radial collapse fade-out.
  - Dedicated `VfxRenderer` 3D pipeline (`PHASELOCK_SHADER`) performs per-part 3D counter-rotation and gyroscopic precession in the vertex shader and true 3D view-vector Fresnel + scrolling helical Siren plasma bands (magenta/violet/bright-cyan accents, tuned to avoid flat-white blowout) in the fragment shader, rendered against the shared reverse-Z `Depth32Float` buffer (`CompareFunction::GreaterEqual`, depth write OFF, additive blend).
  - `VfxRenderer::update` stages both quad VFX and the 3D Phaselock uniform and returns `quad_count + usize::from(phaselock_active)` so `play.rs`'s existing `quads > 0` draw gate activates 3D Phaselock immediately with zero `play.rs` changes.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `fbd6d43fa`, `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'`):
  - `cargo build --workspace --locked -j 8`: exited 0 (`0` warnings).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,519 passed; 0 failed; 70 ignored` across `48` test suites (`0` warnings; includes 6 new synthetic `anim_seq` unit tests and 2 new synthetic 3D Phaselock mesh/animation tests).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: verified after commit (`0 error(s), 0 warning(s)`).
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified after commit (only expected literal `NNN` placeholder warning before hub numbering).
- Installed-game native `AnimSequence` verification (`cargo test -p ow-assets --locked -j 8 --lib anim_seq -- --ignored --nocapture`, 1 passed / 0 failed in 0.71 s):
  - `load_siren_hands_anim_sets`: all 9 Maya first-person hands `AnimSet`s (`232` sequences, including `Anim_Siren.Siren_1st.Phase_Lock_Lift` at 26 frames / 30 fps) decoded and bound cleanly via `AnimSet::bind` to `Char_Siren.Hands_Siren` (decoded natively via `lod0_to_skeletal_mesh`, 47 bones), with finite translations, unit quaternions, zero NaNs, and exact byte exhaustion.
  - Full-package decode sweep: `GD_Siren_Streaming_SF.upk` (13 `AnimSet`s, 309 `AnimSequence`s), `Startup.upk` (6 `AnimSet`s, 107 `AnimSequence`s), and `Sanctuary_Dynamic.upk` (34 `AnimSet`s, 457 `AnimSequence`s) — `873/873` sequences decoded with exact byte exhaustion.
- GPU visual / render verification (`cargo test -p ow-host --locked -j 8 --lib vfx::tests -- --ignored --test-threads=1`, 1 passed / 0 failed in 0.51 s):
  - Verified empty state (black output, `0` staged), quad combat VFX (muzzle/tracer/sparks warm pixels), 3D Phaselock vortex (staged via 3D mesh pipeline with `0` quads, >100 glowing purple/magenta pixels, no white blowout, animated pixel delta across `sim_time` steps, reverse-Z occlusion at `depth_clear = 0.9`), and `0` `wgpu` validation errors.
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). All decoded `AnimSequence` binary layouts, `ACF_PolarEncoded32`/`ACF_PolarEncoded48` formulas, `*NoW` quaternion W-sign reconstruction, and the procedural 3D Phaselock mesh/shader appearance remain **UNVERIFIED** in the running game (AGENTS.md rules 4 & 7).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
