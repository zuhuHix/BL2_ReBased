## 2026-12-08: Wire live Wwise audio bridge and world cues into windowed play

AI-assisted (Antigravity / Gemini 4 Neon). Lane `A3` (`lane/a3-wire-live-play-audio`).

### Scope

Completes the live-play audio integration across the A1 (`AudioEngine` / `WwiseAudioStore`), A2 (`PlayAudioBridge`
cue catalog and snapshot router), I1 (`DoorAudioCue`), and I2 (`WorldAudioCue`) lanes by routing
`Snapshot::world_audio_cues` exhaustively in `PlayAudioBridge::sync_snapshot`, attaching `PlayAudioBridge` to
`PlayDrawer`, and initializing it in windowed `ow-host --play`. No third-party crate, dependency, or sensitive
core file was changed.

### What changed

- **`crates/ow-host/src/audio/cues.rs`**:
  - Extended `PlayAudioBridge::sync_snapshot` to iterate `&snap.world_audio_cues` and exhaustively map all 10
    `WorldAudioCue` variants (`ChestOpen`, `PickupCash`, `PickupAmmo`, `PickupHealth`, `PickupWeapon`,
    `VendorOpen`, `VendorBuy`, `VendorSell`, `VendorDenied`, `VendorClose`) to their matching `PlayAudioCue`
    variants via `dispatch_frame_cue` (no wildcard `_` branch).
- **`crates/ow-host/src/play.rs`**:
  - Added `audio: Option<PlayAudioBridge>` (default `None` in `PlayDrawer::new`, keeping headless runs,
    `--slice-gate`, and unit tests silent) and `audio_sim_time: Option<Duration>` to `PlayDrawer`.
  - Added `PlayDrawer::with_audio(self, audio: PlayAudioBridge) -> PlayDrawer` and optional
    `PlayDrawReport::audio: Option<AudioBridgeStats>` diagnostics.
  - Updated `PlayDrawer::snapshot` to compute a finite, clamped simulation delta `audio_dt` (`0.0` on the first
    snapshot, `raw_dt.min(0.25)` thereafter) and invoke `audio.sync_snapshot(snapshot, audio_dt)` when attached.
- **`crates/ow-host/src/main.rs`**:
  - Initialized `PlayAudioBridge` inside windowed `play()` (`window.is_some()`, never in headless `--play-script`
    or `--slice-gate`): interactive runs (`!scripted`) open live OS audio output via
    `PlayAudioBridge::new(&install.cooked, &map)`, while scripted windowed runs (`script.is_some()`) open
    `PlayAudioBridge::new_headless(Some(&install.cooked), 48_000, &map)` so automated screenshot runs exercise full
    cue resolution and decoding without producing speaker output.
  - Printed a one-line startup summary (`audio: <mode> (<N> cues resolved, <M> clips prewarmed, ambience on|off)`)
    and attached `.with_audio(audio)` to `PlayDrawer`.
- **`crates/ow-host/src/audio/cues/tests.rs`**:
  - Added `sync_snapshot_routes_all_world_audio_cues_exhaustively` verifying all 10 `WorldAudioCue` variants map
    cleanly through `PlayAudioBridge::sync_snapshot`.
  - Added `play_drawer_with_audio_routes_world_cues_and_computes_clamped_dt` verifying default `PlayDrawer` stays
    silent (`report.audio.is_none()`) while `PlayDrawer::with_audio` routes both world cues and grounded footstep
    deltas with `audio_dt == 0.0` on the first frame.

### Verification

- **Crate-edge and static rule checks (`python tests/crate_edges_test.py`)**: `21/21 OK` (N2/N3/N6/N7/R3 and
  dependency closure clean).
- **Host unit tests (`cargo test -p ow-host --locked -j 8`, debug info off)**: `397 passed / 0 failed / 42 ignored`
  (0 compiler warnings), including both new A3 tests (`sync_snapshot_routes_all_world_audio_cues_exhaustively` and
  `play_drawer_with_audio_routes_world_cues_and_computes_clamped_dt`).
- **Leak gate (`python tools/leak_gate.py --strict --range origin/main..HEAD`)**: 0 errors, 0 warnings.
- **Decision index check (`python tools/decisions_index.py --check --baseline origin/main --at HEAD`)**: OK.

### UNVERIFIED items

- Live audible playback through OS speakers during an interactive `ow-host --play` session and perceptual mix
  comparison against the running Borderlands 2 executable remain **UNVERIFIED** on this lane (only synthetic unit
  tests and static checks were executed here; all 27 underlying Wwise cues and 86 candidates were decoded against
  the local BL2 install on lane A2).
- Relative linear cue gains, movement stride/jump/land heuristics, and host stand-in world interaction cue
  triggers remain **UNVERIFIED** against live `bl-sdk` observation.
