## 2026-12-07: Host PlayWorld gameplay synchronization, visual sync, and Ruffle UI wiring (H-PLAY-SYNC)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `H-PLAY-SYNC` (Option 1: `ow-host --play` vertical slice, Wave 2
integration on `origin/main` `19ae9d81b`).

### Scope

Wires the landed Wave-1 host gameplay modules (`ai`, `weapon`, `interact`, `down`, `anim::arms`, `anim::pawns`,
`ui`) into `PlayWorld`, `PlayDrawer`, `sim`, `overlay`, `args`, and `main`, while preserving `--walk`, `--no-world`,
legacy `PlayWorld::with_world`, `PlayInput` source compatibility, and `ParityMode::Reference` invariance.

Owned files only: `crates/ow-host/src/sim.rs`, `crates/ow-host/src/overlay.rs`, `crates/ow-host/src/args.rs`,
`crates/ow-host/src/main.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/script.rs`,
`crates/ow-host/src/play/ui_layer.rs`, `crates/ow-host/src/play/world_sync.rs`, and
`crates/ow-host/src/play/sync_tests.rs`. No edits were made to `crates/ow-world/**`, `crates/ow-ai/**`,
`crates/ow-host/src/world.rs`, `crates/ow-host/src/world/**`, `crates/ow-host/src/down/**`, `crates/ow-host/src/app.rs`,
`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, or `src/`.

### What changed

- `crates/ow-host/src/sim.rs`:
  - Added `PlayActions { interact, reload, phaselock }` and `HostCommand::PlayActions(PlayActions)` without
    changing `PlayInput`'s existing fields (keeping Wave-1 `down::tests` and `app.rs` intact).
  - Extended `Snapshot` with `Send` gameplay readback fields: `arms_action: Option<ArmsAction>`,
    `pawn_snapshots: Option<Vec<WorldPawnSnapshot>>`, `hud: Option<HudSnapshot>`, `ui: Option<UiSnapshot>`,
    and `diagnostics: Vec<GameplayStop>` (`PhaselockHudState`, `HudSnapshot`, `MovieStatus`, `UiSnapshot`,
    `GameplayStop`), all compile-time checked for `Send`.
- `crates/ow-host/src/play/script.rs`:
  - Added `PlayScript`, `SegmentActions`, and `parse_play_script`, accepting every legacy `walk::parse_script`
    line unchanged while adding `e`/`interact`, `r`/`reload`, `p`/`phaselock`, `w`/`wait` flags, comma-separated
    action lists, and shorthand lines (`wait`, `interact`, `reload`, `phaselock`).
- `crates/ow-host/src/play/ui_layer.rs`:
  - Added `load_movie_descriptor`, `install_headless_movie_service` (`ParityMode::Off` only; write-free no-op in
    `ParityMode::Reference`), `sync_hud_variables` (`ow_hud.*` host stand-in variables with finite float checks),
    `HeadlessUiHost` (`RuffleMoviePlayer::new_headless` for headless/scripted runs), and `WindowedUiLayer`
    (`RuffleMoviePlayer::new_wgpu` + `UiCompositor::encode_many` composited with `LoadOp::Load` over the 3D scene).
- `crates/ow-host/src/play/world_sync.rs`:
  - Added `GameplayStepRequest` / `GameplayStepReply` (compile-time `Send`), `GameplayStep`, `GameplayWorld`,
    `GameplayWorldLink` (deep-stack `ow-play-world` thread sized to `ow_vm::interp::STACK_SIZE`), and
    `build_installed_gameplay`.
  - Refuses `ParityMode::Reference` write-free and load-free with `NotYet::not_read`, and validates all incoming
    request floats and `dt` write-free before mutating world state.
  - Per fixed tick in `ParityMode::Off`:
    1. Pushes H4 `Mover` `(Location, Rotation, Velocity)` onto the world player pawn (and `Rotation` onto the
       player controller when declared) after write-free `check_write_in` preflight.
    2. Steps `ow_world::World::tick` (halting cleanly on error/NotYet without swallowing).
    3. Steps `HostAiRuntime` (`SharedHostAiSenses` + `NavLocomotion` backed by `NavMap` + `CollisionWorld`).
    4. Resolves equipped weapon (`resolve_equipped_weapon`, yielding to `--weapon` override when supplied), handles
       reload (`R` / scripted `reload`), steps `Gun::step_combat` against map brushes and world pawn targets,
       dispatches pawn hits via `dispatch_combat_shot`, and emits `ArmsAction::Fire` / `ArmsAction::Reload`.
    5. Runs `HostInteract` aimed pickup / interactive prompt scan, `E` pickup / interactive / Fire-mission use,
       `F` Phaselock targeting and cast (`ArmsAction::PhaselockCast`), and Phaselock cooldown drain.
    6. Steps `DownController` (FFYL / bleed-out / New-U `RespawnHandoff`) and detects authoritative world
       teleport displacement beyond `AUTHORITATIVE_TELEPORT_EPSILON` (`0.5 uu`, host stand-in).
    7. Reads back `WorldFrame`, rich `WorldPawnSnapshot`s (including hidden local player pawn, enemy
       `Alive`/`Downed`/`Dead` pose states, and live `WillowPickup` loot markers), `HudSnapshot`, and
       `HeadlessUiHost` state (`UiSnapshot`), surfacing every subsystem `NotYet` or error on `diagnostics`.
- `crates/ow-host/src/play.rs`:
  - Added `ActionBridge` (`Arc<AtomicU8>`) and `E` / `R` / `F` key latching on `InputCollector` (preserving `E`
    as `FlyCamera` up and ignoring repeat/synthetic presses and focus loss).
  - Wired `PlayWorld` with `with_action_bridge`, `with_play_script`, `with_gameplay_world`, `with_headless_ui`,
    `DownConstraints` gating (`PlayInput`, `MoveInput`, `MovementParams`, `ViewPose`, and FFYL/bleed-out action
    gating), `RespawnHandoff::apply_to_mover`, authoritative teleport pull-back, `Snapshot` population, extended
    `PlayStats` / `stats_text`, and `run_headless_gameplay`.
  - Wired `PlayDrawer` with `with_pawn_spawner`, `with_ui`, `ArmsLayer::trigger_action` from
    `Snapshot::arms_action`, `PawnLayer::sync_snapshots` from `Snapshot::pawn_snapshots` (auto-spawning
    `loot_marker_pawn` for `PawnRole::LootMarker` and calling `prepare_with_device` for new GPU pawns),
    `WindowedUiLayer::encode` after 3D world/pawns/arms and before `Overlay`, and fallback debug HUD bars via
    `overlay::rects_with_hud` when no Ruffle SWF HUD movie is active.
- `crates/ow-host/src/overlay.rs`:
  - Raised `MAX_RECTS` to 24 and added `rects_with_hud` (keeping `rects` unchanged) for placeholder bottom-left
    health, shield, FFYL, and target-prompt debug bars when no Ruffle SWF HUD is active.
- `crates/ow-host/src/args.rs` and `crates/ow-host/src/main.rs`:
  - Added repeatable `--ui-swf FILE` to `Command::Play` and `Command::PlayHeadless` and wired `parse_play_script`,
    `NavMap::from_scene`, `GameplayWorldLink::spawn` (`build_installed_gameplay`), `run_headless_gameplay`,
    `WindowedUiLayer`, dynamic `PawnSpawner`, and `ActionBridge`.
- `crates/ow-host/src/play/sync_tests.rs`:
  - Added 12 synthetic Wave-2 integration tests (invented worlds, geometry, classes, and in-memory SWFs only;
    zero game bytes) covering script parsing, `InputCollector`/`ActionBridge`, `ParityMode::Reference` refusal,
    H4 mover push and authoritative teleport pull-back, weapon auto-resolution/combat/reload/`ArmsAction`,
    dead/deleting/non-resident pawn target filtering, interact prompt/Phaselock/`PawnLayer::sync_snapshots`,
    HUD-less `E` aimed-over-decoy pickup sync (`sync_seen_pickupable`), `DownConstraints` FFYL gating and
    `RespawnHandoff` / `authoritative_teleport` `lift_out_of_solid`, headless Ruffle UI `ow_hud.*` variable sync
    and `overlay::rects_with_hud`, non-finite write-free refusal, and threaded `GameplayWorldLink` +
    `run_headless_gameplay`.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, Rust `1.96.0`, base `origin/main` `19ae9d81b`):
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,384 passed / 0 failed / 60 ignored` across 48 test binaries (`ow-host`: `285 passed / 0 failed / 24 ignored`, +12 new Wave-2 integration tests in `play::sync_tests` plus extended `args::tests`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/decisions_index.py --check --baseline origin/main --at HEAD`: OK.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: `0 error(s), 0 warning(s), 0 baselined, 3 commit(s) scanned` (private names list not present on this checkout).
- Visual validation: not run (heavy windowed/installed-game runs are owned by Runner R).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every Wave-2 host sync rule
  introduced here (H4 `Mover` -> world pawn pose push, `AUTHORITATIVE_TELEPORT_EPSILON = 0.5 uu`, fallback enemy
  cylinder, `E`/`R`/`F` host bindings and interact priority order, FFYL action gating, `ow_hud.*` variable bridge,
  placeholder debug overlay bars, and headless/windowed Ruffle stepping cadence) is a host stand-in and remains
  **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`,
`crates/ow-package/`, and `src/` were not modified).
